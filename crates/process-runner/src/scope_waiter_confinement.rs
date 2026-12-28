// SPDX-License-Identifier: AGPL-3.0-or-later
//! Linux GNU LP64 bootstrap for the trusted, single-threaded embedded waiter.
//! The host waiter stays in the admitted cgroup and keeps its control socket.

use std::{
    ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr, CString, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{MetadataExt, OpenOptionsExt},
            net::UnixStream,
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::Command,
    ptr,
};

use crate::scope_gate_wire::{BootstrapFailure, BootstrapStage, OUTPUT_DIRECTORY};

const NEWUSER: c_int = 0x1000_0000;
const NEWPID: c_int = 0x2000_0000;
const NEWNS: c_int = 0x0002_0000;
const RECURSIVE: c_ulong = 16_384;
const PRIVATE: c_ulong = 1 << 18;
const RDONLY: c_ulong = 1;
const NOSUID: c_ulong = 2;
const NODEV: c_ulong = 4;
const NOEXEC: c_ulong = 8;
const NO_NEW_PRIVS: c_int = 38;
const SET_SECUREBITS: c_int = 28;
const SET_SECCOMP: c_int = 22;
const SECUREBITS: c_ulong = 0x0f; // NOROOT and NO_SETUID_FIXUP, both locked.
const AT_FDCWD: c_int = -100;
const AT_EMPTY_PATH: c_int = 0x1000;
// The supported GNU architectures use different values for these open flags.
#[cfg(target_arch = "x86_64")]
const OUTPUT_OPEN_FLAGS: c_int = 0x10000 | 0x20000;
#[cfg(target_arch = "aarch64")]
const OUTPUT_OPEN_FLAGS: c_int = 0x4000 | 0x8000;
const AT_RECURSIVE: c_int = 0x8000;
const OPEN_TREE_CLONE: c_int = 1;
const OPEN_TREE_CLOEXEC: c_int = 0x80000;
const MOVE_MOUNT_F_EMPTY_PATH: c_int = 4;
const CLOSE_RANGE_CLOEXEC: c_uint = 4;
const OPEN_TREE: c_long = 428;
const MOVE_MOUNT: c_long = 429;
const CLOSE_RANGE: c_long = 436;
const MOUNT_SETATTR: c_long = 442;
const LANDLOCK_CREATE_RULESET: c_long = 444;
const LANDLOCK_ADD_RULE: c_long = 445;
const LANDLOCK_RESTRICT_SELF: c_long = 446;
const MOUNTINFO_LIMIT: u64 = 1 << 20;
const LL_WRITE_FILE: u64 = 1 << 1;
const LL_REMOVE_DIR: u64 = 1 << 4;
const LL_REMOVE_FILE: u64 = 1 << 5;
const LL_MAKE_CHAR: u64 = 1 << 6;
const LL_MAKE_DIR: u64 = 1 << 7;
const LL_MAKE_REG: u64 = 1 << 8;
const LL_MAKE_SOCK: u64 = 1 << 9;
const LL_MAKE_FIFO: u64 = 1 << 10;
const LL_MAKE_BLOCK: u64 = 1 << 11;
const LL_MAKE_SYM: u64 = 1 << 12;
const LL_REFER: u64 = 1 << 13;
const LL_TRUNCATE: u64 = 1 << 14;
const WRITE_OUTPUT: u64 = LL_WRITE_FILE
    | LL_REMOVE_DIR
    | LL_REMOVE_FILE
    | LL_MAKE_DIR
    | LL_MAKE_REG
    | LL_MAKE_SOCK
    | LL_MAKE_FIFO
    | LL_MAKE_SYM
    | LL_REFER
    | LL_TRUNCATE;
const WRITE_RIGHTS: u64 = WRITE_OUTPUT | LL_MAKE_CHAR | LL_MAKE_BLOCK;
const SCRATCH: &str = "/run/filament-proof-tmp";

#[repr(C)]
struct MountAttrs {
    set: u64,
    clear: u64,
    propagation: u64,
    userns: u64,
}

#[repr(C, packed)]
struct PathRule {
    allowed: u64,
    directory: c_int,
}

#[repr(C)]
struct CapabilityHeader {
    version: u32,
    pid: c_int,
}

#[repr(C)]
struct CapabilityData {
    effective: u32,
    permitted: u32,
    inheritable: u32,
}

#[repr(C)]
struct Instruction {
    code: u16,
    yes: u8,
    no: u8,
    value: u32,
}

#[repr(C)]
struct Filter {
    len: u16,
    code: *const Instruction,
}

const _: () = {
    assert!(std::mem::size_of::<MountAttrs>() == 32);
    assert!(std::mem::size_of::<PathRule>() == 12);
    assert!(std::mem::size_of::<CapabilityData>() == 12);
    assert!(std::mem::size_of::<Instruction>() == 8);
    assert!(std::mem::offset_of!(Filter, code) == 8);
};

extern "C" {
    fn syscall(number: c_long, ...) -> c_long;
    fn unshare(flags: c_int) -> c_int;
    fn mount(
        source: *const c_char,
        target: *const c_char,
        kind: *const c_char,
        flags: c_ulong,
        data: *const c_void,
    ) -> c_int;
    fn geteuid() -> u32;
    fn getegid() -> u32;
    fn prctl(option: c_int, ...) -> c_int;
    fn capset(header: *const CapabilityHeader, data: *const CapabilityData) -> c_int;
    fn write(fd: c_int, bytes: *const c_void, len: usize) -> isize;
}

fn checked(result: c_long) -> io::Result<c_long> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn path_string(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid confinement path"))
}

fn mount_at(
    source: Option<&CStr>,
    path: &CStr,
    kind: Option<&CStr>,
    flags: c_ulong,
    data: Option<&CStr>,
) -> io::Result<()> {
    // SAFETY: every non-null pointer is a live NUL-terminated argument.
    checked(unsafe {
        mount(
            source.map_or(ptr::null(), CStr::as_ptr),
            path.as_ptr(),
            kind.map_or(ptr::null(), CStr::as_ptr),
            flags,
            data.map_or(ptr::null(), |data| data.as_ptr().cast()),
        )
    } as c_long)?;
    Ok(())
}

fn mount_attrs(fd: c_int, name: &CStr, flags: c_int, set: u64) -> io::Result<()> {
    let attributes = MountAttrs {
        set,
        clear: 0,
        propagation: 0,
        userns: 0,
    };
    // SAFETY: `attributes` is the Linux mount_attr layout and `name` is live.
    checked(unsafe {
        syscall(
            MOUNT_SETATTR,
            fd,
            name.as_ptr(),
            flags,
            &attributes as *const MountAttrs,
            std::mem::size_of::<MountAttrs>(),
        )
    })?;
    Ok(())
}

fn detached_mount(path: &CStr, restriction: u64) -> io::Result<OwnedFd> {
    clone_mount(AT_FDCWD, path, 0, restriction)
}

fn clone_mount(
    directory: c_int,
    path: &CStr,
    flags: c_int,
    restriction: u64,
) -> io::Result<OwnedFd> {
    // SAFETY: this opens a detached cloned mount rooted at a live path string.
    let fd = checked(unsafe {
        syscall(
            OPEN_TREE,
            directory,
            path.as_ptr(),
            OPEN_TREE_CLONE | OPEN_TREE_CLOEXEC | flags,
        )
    })?;
    // SAFETY: open_tree returned a new owned descriptor.
    let fd = unsafe { OwnedFd::from_raw_fd(fd as c_int) };
    mount_attrs(fd.as_raw_fd(), c"", AT_EMPTY_PATH, restriction)?;
    Ok(fd)
}

fn attach_mount(fd: OwnedFd, path: &CStr) -> io::Result<()> {
    // SAFETY: the owned descriptor is a detached mount and both path arguments are live.
    checked(unsafe {
        syscall(
            MOVE_MOUNT,
            fd.as_raw_fd(),
            c"".as_ptr(),
            AT_FDCWD,
            path.as_ptr(),
            MOVE_MOUNT_F_EMPTY_PATH,
        )
    })?;
    Ok(())
}

fn decode_mount_path(input: &[u8]) -> io::Result<PathBuf> {
    let mut output = Vec::with_capacity(input.len());
    let mut input = input.iter().copied();
    while let Some(byte) = input.next() {
        if byte == b'\\' {
            let mut value = 0_u16;
            for _ in 0..3 {
                let digit = input
                    .next()
                    .filter(|n| matches!(n, b'0'..=b'7'))
                    .ok_or_else(|| io::Error::other("invalid mountinfo escape"))?;
                value = value * 8 + u16::from(digit - b'0');
            }
            output
                .push(u8::try_from(value).map_err(|_| io::Error::other("invalid mountinfo byte"))?);
        } else {
            output.push(byte);
        }
    }
    let path = PathBuf::from(OsString::from_vec(output));
    if !path.is_absolute() {
        return Err(io::Error::other("mountinfo path is relative"));
    }
    Ok(path)
}

fn mounts() -> io::Result<Vec<(PathBuf, bool)>> {
    let mut bytes = Vec::new();
    File::open("/proc/self/mountinfo")?
        .take(MOUNTINFO_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MOUNTINFO_LIMIT {
        return Err(io::Error::other("confinement mount table exceeds limit"));
    }
    let mut mounts = Vec::new();
    for line in bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
    {
        let missing = || io::Error::other("malformed mountinfo row");
        let mut fields = line.split(|byte| *byte == b' ');
        let path = decode_mount_path(fields.nth(4).ok_or_else(missing)?)?;
        fields
            .by_ref()
            .find(|field| *field == b"-")
            .ok_or_else(missing)?;
        let hidden = matches!(
            fields.next().ok_or_else(missing)?,
            b"proc"
                | b"cgroup"
                | b"cgroup2"
                | b"sysfs"
                | b"tracefs"
                | b"debugfs"
                | b"securityfs"
                | b"bpf"
        );
        mounts.push((path, hidden));
    }
    mounts.sort_by_key(|(path, _)| path.components().count());
    Ok(mounts)
}

fn hidden_path(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

fn output_info(directory: &File, uid: u32) -> io::Result<(u64, u64)> {
    let status = directory.metadata()?;
    let descriptor = format!("/proc/self/fd/{}", directory.as_raw_fd());
    if !status.is_dir()
        || status.uid() != uid
        || status.mode() & 0o7777 != 0o700
        || fs::read_dir(descriptor)?.next().transpose()?.is_some()
    {
        return Err(io::Error::other(
            "proof output authority is not a fresh private directory",
        ));
    }
    Ok((status.dev(), status.ino()))
}

pub(super) fn prepare(
    command: &Command,
    output: File,
    stage: &mut BootstrapStage,
) -> io::Result<(Command, UnixStream)> {
    use BootstrapStage::*;

    *stage = Authority;
    // SAFETY: get*id have no side effects and require no arguments.
    let (uid, gid) = unsafe { (geteuid(), getegid()) };
    if uid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "proof worker requires an unprivileged launcher",
        ));
    }
    // Pin the selected supervisor inode while still in its user namespace.
    // Following another process's /proc/<pid>/exe may be denied after unshare.
    let executable = File::open(command.get_program())?;
    if !executable.metadata()?.is_file() {
        return Err(io::Error::other("confined worker executable is not a file"));
    }
    let output_identity = output_info(&output, uid)?;
    let output_path = fs::read_link(format!("/proc/self/fd/{}", output.as_raw_fd()))?;
    *stage = Namespaces;
    // SAFETY: this waiter is single-threaded. NEWPID applies to its next child.
    checked(unsafe { unshare(NEWUSER | NEWNS | NEWPID) } as c_long)?;
    *stage = IdentityMap;
    fs::write("/proc/self/uid_map", format!("{uid} {uid} 1\n"))?;
    fs::write("/proc/self/setgroups", b"deny\n")?;
    fs::write("/proc/self/gid_map", format!("{gid} {gid} 1\n"))?;
    *stage = MountInventory;
    mount_at(None, c"/", None, PRIVATE | RECURSIVE, None)?;
    let table = mounts()?;
    let mut hidden: Vec<_> = ["/proc", "/run", "/sys"]
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let mut aliases = Vec::new();
    for (path, sensitive) in &table {
        if *sensitive && !hidden_path(path, &hidden) {
            hidden.push(path.clone());
            aliases.push(path_string(path)?);
        }
    }
    let cwd = std::env::current_dir()?;
    if hidden_path(&cwd, &hidden) {
        return Err(io::Error::other("proof workspace is under a masked mount"));
    }
    *stage = OutputClone;
    if !output_path.is_absolute()
        || hidden_path(&output_path, &hidden)
        || output_path.starts_with("/dev")
        || cwd.starts_with(&output_path)
        || output_path.starts_with(&cwd)
        || table
            .iter()
            .any(|(mount, _)| mount.starts_with(&output_path))
    {
        return Err(io::Error::other(
            "proof output overlaps an input, device or nested mount",
        ));
    }
    // Reopen in the private mount namespace and verify against the original grant.
    let local = OpenOptions::new()
        .read(true)
        .custom_flags(OUTPUT_OPEN_FLAGS)
        .open(&output_path)?;
    if output_info(&local, uid)? != output_identity {
        return Err(io::Error::other(
            "proof output directory identity changed before mounting",
        ));
    }
    let writable = clone_mount(
        local.as_raw_fd(),
        c"",
        AT_EMPTY_PATH,
        NOSUID | NODEV | NOEXEC,
    )?;
    drop(local);
    drop(output);

    *stage = Devices;
    let devices = [c"/dev/null", c"/dev/zero", c"/dev/urandom"]
        .map(|path| detached_mount(path, NOSUID).map(|fd| (fd, path)));
    mount_at(
        Some(c"tmpfs"),
        c"/dev",
        Some(c"tmpfs"),
        NOSUID | NOEXEC,
        Some(c"size=4096,mode=755"),
    )?;
    for path in ["/dev/null", "/dev/zero", "/dev/urandom"] {
        File::create(path)?;
    }

    *stage = PrivateRunMount;
    mount_at(
        Some(c"tmpfs"),
        c"/run",
        Some(c"tmpfs"),
        NOSUID | NODEV,
        Some(c"size=1048576,mode=755"),
    )?;
    fs::create_dir(SCRATCH)?;
    fs::create_dir(OUTPUT_DIRECTORY)?;
    *stage = HostMounts;
    for alias in aliases {
        hide(&alias)?;
    }
    hide(c"/sys")?;
    mount_attrs(AT_FDCWD, c"/", AT_RECURSIVE, RDONLY | NOSUID | NODEV)?;
    *stage = OutputMount;
    let output_target = CString::new(OUTPUT_DIRECTORY).expect("fixed output path contains no NUL");
    attach_mount(writable, &output_target)?;
    *stage = Devices;
    for device in devices {
        let (fd, path) = device?;
        attach_mount(fd, path)?;
    }
    *stage = ScratchMount;
    mount_at(
        Some(c"tmpfs"),
        c"/run/filament-proof-tmp",
        Some(c"tmpfs"),
        NOSUID | NODEV,
        Some(c"size=67108864,mode=700"),
    )?;

    *stage = LandlockRules;
    let rules = filesystem_rules()?;
    *stage = Spawn;
    let (diagnostic, child_diagnostic) = UnixStream::pair()?;
    // The child sees this descriptor through its freshly mounted procfs. It remains
    // pinned through exec and closes only after the kernel has loaded the ELF.
    let mut target = Command::new(format!("/proc/self/fd/{}", executable.as_raw_fd()));
    target
        .args(command.get_args())
        .env_clear()
        .env("TMPDIR", SCRATCH);
    for (key, value) in command.get_envs() {
        if let Some(value) = value {
            target.env(key, value);
        }
    }
    let filter = syscall_filter();
    // SAFETY: the configured hook uses only Linux syscalls, raw FDs owned by
    // its closure and preallocated buffers. It runs before any untrusted exec.
    unsafe {
        target.pre_exec(move || {
            let _pinned_image = &executable;
            let mut stage = ChildProc;
            restrict_child(&rules, &filter, &mut stage).map_err(|error| {
                let bytes = BootstrapFailure::at(stage, &error).encode();
                // The fixed frame is sent before exec to the waiter-owned, CLOEXEC peer.
                // write is async-signal-safe.
                write(
                    child_diagnostic.as_raw_fd(),
                    bytes.as_ptr().cast(),
                    bytes.len(),
                );
                error
            })
        });
    }
    Ok((target, diagnostic))
}

fn hide(path: &CStr) -> io::Result<()> {
    mount_at(
        Some(c"tmpfs"),
        path,
        Some(c"tmpfs"),
        RDONLY | NOSUID | NODEV | NOEXEC,
        Some(c"size=4096,mode=000"),
    )
}

fn filesystem_rules() -> io::Result<OwnedFd> {
    // SAFETY: querying the version passes the documented null/zero arguments.
    let abi = checked(unsafe {
        syscall(
            LANDLOCK_CREATE_RULESET,
            ptr::null::<c_void>(),
            0_usize,
            1_u32,
        )
    })?;
    if abi < 3 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Landlock truncate protection is unavailable",
        ));
    }
    // SAFETY: the v1-sized attribute contains one live handled-access mask.
    let fd = checked(unsafe {
        syscall(
            LANDLOCK_CREATE_RULESET,
            &WRITE_RIGHTS as *const u64,
            std::mem::size_of::<u64>(),
            0_u32,
        )
    })?;
    // SAFETY: create_ruleset returned a new owned descriptor.
    let rules = unsafe { OwnedFd::from_raw_fd(fd as c_int) };
    for path in [OUTPUT_DIRECTORY, SCRATCH] {
        let directory = File::open(path)?;
        let rule = PathRule {
            allowed: WRITE_OUTPUT,
            directory: directory.as_raw_fd(),
        };
        // SAFETY: the packed PathRule matches landlock_path_beneath_attr and the directory is open.
        checked(unsafe {
            syscall(
                LANDLOCK_ADD_RULE,
                rules.as_raw_fd(),
                1_u32,
                &rule as *const PathRule,
                0_u32,
            )
        })?;
    }
    let null = File::open("/dev/null")?;
    let rule = PathRule {
        allowed: LL_WRITE_FILE,
        directory: null.as_raw_fd(),
    };
    // SAFETY: a live file descriptor and the Linux packed rule permit writes to /dev/null alone.
    checked(unsafe {
        syscall(
            LANDLOCK_ADD_RULE,
            rules.as_raw_fd(),
            1_u32,
            &rule as *const PathRule,
            0_u32,
        )
    })?;
    Ok(rules)
}

fn restrict_child(
    rules: &OwnedFd,
    instructions: &[Instruction],
    stage: &mut BootstrapStage,
) -> io::Result<()> {
    use BootstrapStage::*;
    mount_at(
        Some(c"proc"),
        c"/proc",
        Some(c"proc"),
        RDONLY | NOSUID | NODEV | NOEXEC,
        None,
    )?;
    let header = CapabilityHeader {
        version: 0x2008_0522,
        pid: 0,
    };
    let caps = [
        CapabilityData {
            effective: 0,
            permitted: 0,
            inheritable: 0,
        },
        CapabilityData {
            effective: 0,
            permitted: 0,
            inheritable: 0,
        },
    ];
    let filter = Filter {
        len: instructions.len() as u16,
        code: instructions.as_ptr(),
    };
    // SAFETY: fixed Linux ABI calls operate on this child, existing FDs and
    // live, layout-checked argument buffers. On failure the child never execs.
    unsafe {
        *stage = ChildSecureBits;
        checked(prctl(
            SET_SECUREBITS,
            SECUREBITS,
            0 as c_ulong,
            0 as c_ulong,
            0 as c_ulong,
        ) as c_long)?;
        *stage = ChildPrivileges;
        checked(prctl(
            NO_NEW_PRIVS,
            1 as c_ulong,
            0 as c_ulong,
            0 as c_ulong,
            0 as c_ulong,
        ) as c_long)?;
        *stage = ChildCapabilities;
        checked(capset(&header, caps.as_ptr()) as c_long)?;
        *stage = ChildLandlock;
        checked(syscall(LANDLOCK_RESTRICT_SELF, rules.as_raw_fd(), 0_u32))?;
        *stage = ChildDescriptors;
        checked(syscall(
            CLOSE_RANGE,
            3_u32,
            c_uint::MAX,
            CLOSE_RANGE_CLOEXEC,
        ))?;
        *stage = ChildSeccomp;
        checked(prctl(
            SET_SECCOMP,
            2 as c_ulong,
            &filter as *const Filter,
            0 as c_ulong,
            0 as c_ulong,
        ) as c_long)?;
    }
    Ok(())
}

fn syscall_filter() -> Vec<Instruction> {
    const LOAD: u16 = 0x20;
    const JEQ: u16 = 0x15;
    const JSET: u16 = 0x45;
    const RET: u16 = 6;
    const KILL: u32 = 0x8000_0000;
    const ERRNO: u32 = 0x0005_0000;
    const ALLOW: u32 = 0x7fff_0000;
    #[cfg(target_arch = "x86_64")]
    const ABI: (u32, u32, &[u32]) = (
        0xc000_003e,
        56,
        &[
            // New sockets, connection and ancillary FD transport.
            41, 42, 43, 46, 47, 49, 50, 288, 299, 307,
            // Process introspection, VFS and host management.
            101, 155, 161, 165, 166, 169, 170, 175, 176, 179, 246, 248, 249, 250, 272, 298, 303,
            304, 308, 310, 311, 313, 321, 323,
        ],
    );
    #[cfg(target_arch = "aarch64")]
    const ABI: (u32, u32, &[u32]) = (
        0xc000_00b7,
        220,
        &[
            198, 203, 202, 211, 212, 200, 201, 242, 243, 269, 117, 41, 51, 40, 39, 142, 161, 105,
            106, 60, 104, 217, 218, 219, 97, 241, 264, 265, 268, 270, 271, 273, 280, 282,
        ],
    );
    let instruction = |code, yes, no, value| Instruction {
        code,
        yes,
        no,
        value,
    };
    let mut result = vec![
        instruction(LOAD, 0, 0, 4), // seccomp_data.arch
        instruction(JEQ, 1, 0, ABI.0),
        instruction(RET, 0, 0, KILL),
        instruction(LOAD, 0, 0, 0), // seccomp_data.nr
        instruction(JSET, 0, 1, 0x4000_0000),
        instruction(RET, 0, 0, KILL), // x32 alternate numbering
        instruction(JEQ, 0, 1, 435),
        instruction(RET, 0, 0, ERRNO | 38), // clone3: use legacy clone
        instruction(JEQ, 0, 4, ABI.1),
        instruction(LOAD, 0, 0, 16), // legacy clone flags (arg0, low 32 bits on both LE targets)
        instruction(JSET, 0, 1, 0x7e02_0080),
        instruction(RET, 0, 0, ERRNO | 1),
        instruction(RET, 0, 0, ALLOW),
    ];
    for number in ABI
        .2
        .iter()
        .copied()
        .chain([425, 426, 427, 428, 429, 430, 431, 432, 433, 438, 442, 457])
    {
        result.push(instruction(JEQ, 0, 1, number));
        result.push(instruction(RET, 0, 0, ERRNO | 1));
    }
    result.push(instruction(RET, 0, 0, ALLOW));
    result
}
