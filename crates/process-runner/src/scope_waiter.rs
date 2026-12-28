//! The initial process in a memory scope. It waits for the parent's grant
//! before executing or supervising the target.

use std::{
    env,
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{FromRawFd, OwnedFd, RawFd},
        unix::{
            ffi::OsStrExt,
            net::UnixStream,
            process::{CommandExt, ExitStatusExt},
        },
    },
    process::{Command, ExitCode},
};

mod scope_gate_wire;
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod scope_waiter_confinement;
mod scope_waiter_fd;
use scope_gate_wire::{
    BootstrapFailure, BootstrapStage, CONFINEMENT_FAILURE, GRANT, READY, RELEASE,
    ROOT_CONFINED_GRANT, ROOT_CONFINED_STDIO_GRANT, ROOT_GRANT, ROOT_WORKER_GRANT, TARGET_STATUS,
    TARGET_STATUS_LEN, WORKER_ABI,
};

fn main() -> ExitCode {
    match wait_and_exec() {
        Ok(status) => status,
        Err(error) => {
            eprintln!("memory scope waiter: {error}");
            ExitCode::FAILURE
        }
    }
}

fn wait_and_exec() -> io::Result<ExitCode> {
    let mut input = env::args().skip(1);
    let mut descriptor = || {
        input
            .next()
            .and_then(|arg| arg.parse::<RawFd>().ok())
            .filter(|fd| *fd >= 3)
            .ok_or_else(|| io::Error::other("scope waiter did not receive a descriptor"))
    };
    let image = descriptor()?;
    let args = descriptor()?;
    let socket = descriptor()?;
    let arg_count = input
        .next()
        .and_then(|arg| arg.parse::<usize>().ok())
        .ok_or_else(|| io::Error::other("scope waiter did not receive an argument count"))?;
    let clear_environment = input
        .next()
        .and_then(|arg| arg.parse::<bool>().ok())
        .ok_or_else(|| io::Error::other("scope waiter did not receive an environment policy"))?;

    // SAFETY: the launcher gives this private entry point three distinct, open descriptors:
    // its embedded image, its sealed payload and its gate socket. Each is adopted once.
    let (image, args, socket) = unsafe {
        (
            OwnedFd::from_raw_fd(image),
            File::from_raw_fd(args),
            UnixStream::from_raw_fd(socket),
        )
    };
    drop(image);
    let mut socket = socket;
    socket.write_all(&[READY])?;
    socket.write_all(&std::process::id().to_le_bytes())?;
    let mut token = [0];
    let mut supervisor = match socket.read_exact(&mut token) {
        Ok(()) if token == [GRANT] => None,
        // On Linux `try_clone` duplicates with close-on-exec. Drop the
        // originally inherited descriptor before spawning the target.
        Ok(())
            if token == [ROOT_GRANT]
                || (WORKER_ABI
                    && matches!(
                        token[0],
                        ROOT_WORKER_GRANT | ROOT_CONFINED_GRANT | ROOT_CONFINED_STDIO_GRANT
                    )) =>
        {
            Some(socket.try_clone()?)
        }
        Ok(()) => return Err(io::Error::other("invalid memory scope grant")),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(ExitCode::FAILURE),
        Err(error) => return Err(error),
    };
    let stdio = token == [ROOT_CONFINED_STDIO_GRANT];
    let confined = stdio || token == [ROOT_CONFINED_GRANT];
    let worker = confined || token == [ROOT_WORKER_GRANT];
    drop(socket);

    let mut payload = Vec::new();
    io::BufReader::new(args).read_to_end(&mut payload)?;
    let mut fields = payload
        .strip_suffix(&[0])
        .ok_or_else(|| io::Error::other("invalid memory scope payload"))?
        .split(|&byte| byte == 0)
        .map(OsStr::from_bytes);
    let program = fields
        .next()
        .ok_or_else(|| io::Error::other("missing memory scope target"))?;
    let mut command = Command::new(program);
    if clear_environment {
        command.env_clear();
    }
    for _ in 0..arg_count {
        command.arg(
            fields
                .next()
                .ok_or_else(|| io::Error::other("missing memory scope target argument"))?,
        );
    }
    for entry in fields {
        let bytes = entry.as_bytes();
        if let Some(equals) = bytes.iter().position(|&byte| byte == b'=') {
            command.env(
                OsStr::from_bytes(&bytes[..equals]),
                OsStr::from_bytes(&bytes[equals + 1..]),
            );
        } else {
            command.env_remove(entry);
        }
    }
    let Some(socket) = supervisor.as_mut() else {
        return Err(command.exec());
    };
    let status = if worker {
        let mut stage = BootstrapStage::Transport;
        match scope_waiter_fd::with_worker_endpoint(
            socket,
            &mut command,
            confined,
            stdio,
            &mut stage,
        ) {
            Ok(status) => status,
            Err(error) if confined => {
                let mut report = [0; TARGET_STATUS_LEN];
                report[0] = CONFINEMENT_FAILURE;
                report[1..].copy_from_slice(&BootstrapFailure::at(stage, &error).encode());
                socket.write_all(&report)?;
                eprintln!("proof worker confinement stage: {stage:?}");
                return Err(error);
            }
            Err(error) => return Err(error),
        }
    } else {
        command.status()?
    };
    let mut report = [0; TARGET_STATUS_LEN];
    report[0] = TARGET_STATUS;
    report[1..].copy_from_slice(&status.into_raw().to_le_bytes());
    socket.write_all(&report)?;
    socket.read_exact(&mut token)?;
    if token != [RELEASE] {
        return Err(io::Error::other("invalid proof root release"));
    }
    Ok(ExitCode::SUCCESS)
}
