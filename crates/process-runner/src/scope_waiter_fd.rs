// SPDX-License-Identifier: AGPL-3.0-or-later
//! The stand-alone waiter is built with rustc. This receive ABI is only used
//! on the released Linux GNU LP64 targets, with no fallback on other targets.

use std::{io, os::unix::net::UnixStream, process::Command};

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64"),
))]
pub(super) use linux::with_worker_endpoint;

#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64"),
)))]
pub(super) fn with_worker_endpoint(
    _: &UnixStream,
    _: &mut Command,
    _: bool,
    _: bool,
    _: &mut crate::scope_gate_wire::BootstrapStage,
) -> io::Result<std::process::ExitStatus> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "root worker endpoint ABI is unavailable",
    ))
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64"),
))]
mod linux {
    use std::{
        ffi::{c_int, c_uint, c_void},
        io::{Read, Write},
        mem::{offset_of, size_of},
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::process::CommandExt,
        },
        process::{ExitStatus, Stdio},
        ptr,
    };

    use super::{io, Command, UnixStream};
    use crate::scope_gate_wire::{
        BootstrapFailure, BootstrapStage, CONFINED_READY, OUTPUT_ENDPOINT, TARGET_STATUS_LEN,
        WORKER_ENDPOINT, WORKER_FD_ENV, WORKER_START,
    };

    const SOL_SOCKET: c_int = 1;
    const SCM_RIGHTS: c_int = 1;
    const MSG_CTRUNC: c_int = 0x08;
    const MSG_TRUNC: c_int = 0x20;
    const MSG_CMSG_CLOEXEC: c_int = 0x4000_0000;
    const F_GETFD: c_int = 1;
    const F_SETFD: c_int = 2;
    const FD_CLOEXEC: c_int = 1;

    #[repr(C)]
    struct IoVector {
        base: *mut c_void,
        len: usize,
    }

    #[repr(C)]
    struct Message {
        name: *mut c_void,
        name_len: c_uint,
        vectors: *mut IoVector,
        vector_len: usize,
        control: *mut c_void,
        control_len: usize,
        flags: c_int,
    }

    #[repr(C)]
    struct Header {
        len: usize,
        level: c_int,
        kind: c_int,
    }

    const _: () = {
        assert!(size_of::<IoVector>() == 16 && offset_of!(IoVector, len) == 8);
        assert!(size_of::<Message>() == 56);
        assert!(offset_of!(Message, name_len) == 8 && offset_of!(Message, vectors) == 16);
        assert!(offset_of!(Message, vector_len) == 24 && offset_of!(Message, control) == 32);
        assert!(offset_of!(Message, control_len) == 40 && offset_of!(Message, flags) == 48);
        assert!(size_of::<Header>() == 16 && offset_of!(Header, kind) == 12);
    };

    extern "C" {
        fn recvmsg(socket: c_int, message: *mut Message, flags: c_int) -> isize;
        fn fcntl(fd: c_int, command: c_int, ...) -> c_int;
    }

    fn fd_flags(fd: c_int) -> io::Result<c_int> {
        // SAFETY: F_GETFD takes no variadic argument and changes no state.
        let result = unsafe { fcntl(fd, F_GETFD) };
        if result < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(result)
        }
    }

    fn receive(socket: &UnixStream, expected_token: u8) -> io::Result<OwnedFd> {
        let mut token = [0u8; 1];
        let mut vector = IoVector {
            base: token.as_mut_ptr().cast(),
            len: token.len(),
        };
        // CMSG_SPACE for one descriptor on both supported ABIs, aligned for
        // cmsghdr. Padding can also fit a second descriptor; close it on refusal.
        let mut control = [0u64; 3];
        let mut message = Message {
            name: ptr::null_mut(),
            name_len: 0,
            vectors: &mut vector,
            vector_len: 1,
            control: control.as_mut_ptr().cast(),
            control_len: size_of::<[u64; 3]>(),
            flags: 0,
        };
        let received = loop {
            // SAFETY: all nested buffers are live, aligned and writable for their declared lengths.
            let result = unsafe { recvmsg(socket.as_raw_fd(), &mut message, MSG_CMSG_CLOEXEC) };
            if result >= 0 {
                break result;
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        };
        let invalid =
            || io::Error::other("proof root waiter received invalid endpoint ancillary data");
        if message.control_len < size_of::<Header>() {
            return Err(invalid());
        }
        // SAFETY: the fixed aligned initialized control buffer contains at least a header.
        let header = unsafe { &*control.as_ptr().cast::<Header>() };
        if header.level != SOL_SOCKET || header.kind != SCM_RIGHTS {
            return Err(invalid());
        }
        let count = header
            .len
            .min(message.control_len)
            .min(size_of::<[u64; 3]>())
            .saturating_sub(size_of::<Header>())
            / size_of::<c_int>();
        let mut descriptors = [None, None];
        for (index, slot) in descriptors.iter_mut().take(count).enumerate() {
            // SAFETY: this SCM_RIGHTS payload word is within the initialized control buffer.
            let fd = unsafe { control.as_ptr().add(2).cast::<c_int>().add(index).read() };
            if fd >= 0 {
                // SAFETY: the kernel assigned a uniquely owned received descriptor in each word.
                *slot = Some(unsafe { OwnedFd::from_raw_fd(fd) });
            }
        }
        if received != 1
            || token != [expected_token]
            || count != 1
            || message.control_len != size_of::<[u64; 3]>()
            || header.len != size_of::<Header>() + size_of::<c_int>()
            || message.flags & (MSG_CTRUNC | MSG_TRUNC) != 0
        {
            return Err(invalid());
        }
        let fd = descriptors[0].take().ok_or_else(invalid)?;
        if fd.as_raw_fd() < 3 || fd_flags(fd.as_raw_fd())? & FD_CLOEXEC == 0 {
            return Err(invalid());
        }
        Ok(fd)
    }

    pub(crate) fn with_worker_endpoint(
        mut socket: &UnixStream,
        command: &mut Command,
        confined: bool,
        stdio: bool,
        stage: &mut BootstrapStage,
    ) -> io::Result<ExitStatus> {
        let endpoint = receive(socket, WORKER_ENDPOINT)?;
        let output = if confined {
            Some(receive(socket, OUTPUT_ENDPOINT)?)
        } else {
            None
        };
        let mut start = [0];
        socket.read_exact(&mut start)?;
        if start != [WORKER_START] {
            return Err(io::Error::other(
                "proof root waiter received invalid worker start",
            ));
        }
        let mut prepared = if let Some(output) = output {
            Some(crate::scope_waiter_confinement::prepare(
                command,
                output.into(),
                stage,
            )?)
        } else {
            None
        };
        let command = prepared.as_mut().map_or(command, |(command, _)| command);
        let target = if stdio {
            command.stdin(Stdio::from(endpoint));
            let target = command.spawn();
            // Command retains its Stdio after spawn. Close the waiter's copy before
            // waiting, including when exec or the pre-exec confinement setup failed.
            command.stdin(Stdio::null());
            target
        } else {
            let fd = endpoint.as_raw_fd();
            command.env(WORKER_FD_ENV, fd.to_string());
            // SAFETY: this hook runs in the target child only. fcntl is async-signal
            // safe and changes flags on the one descriptor owned through spawn.
            unsafe {
                command.pre_exec(move || {
                    if fcntl(fd, F_SETFD, 0 as c_int) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let target = command.spawn();
            drop(endpoint);
            target
        };
        let diagnostic = prepared.take().map(|(_, reader)| reader);
        let mut target = match target {
            Ok(target) => target,
            Err(error) => {
                if let Some(mut reader) = diagnostic {
                    let mut bytes = [0; 4];
                    if reader.read_exact(&mut bytes).is_ok() {
                        if let Some(failure) = BootstrapFailure::decode(bytes) {
                            *stage = failure.stage;
                            return Err(failure.error());
                        }
                    }
                }
                return Err(error);
            }
        };
        if confined {
            let mut ready = [0; TARGET_STATUS_LEN];
            ready[0] = CONFINED_READY;
            socket.write_all(&ready)?;
        }
        target.wait()
    }
}
