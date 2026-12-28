//! Tokens shared by the parent and the embedded waiter on their private socket.

pub(super) const READY: u8 = 1;
pub(super) const GRANT: u8 = 2;
pub(super) const READY_MESSAGE_LEN: usize = 1 + std::mem::size_of::<u32>();
pub(super) const ROOT_GRANT: u8 = 3;
pub(super) const TARGET_STATUS: u8 = 4;
pub(super) const RELEASE: u8 = 5;
pub(super) const TARGET_STATUS_LEN: usize = 1 + std::mem::size_of::<i32>();
pub(super) const ROOT_WORKER_GRANT: u8 = 6;
pub(super) const WORKER_ENDPOINT: u8 = 7;
pub(super) const WORKER_START: u8 = 8;
pub(super) const ROOT_CONFINED_GRANT: u8 = 9;
pub(super) const CONFINED_READY: u8 = 10;
pub(super) const CONFINEMENT_FAILURE: u8 = 11;
pub(super) const OUTPUT_ENDPOINT: u8 = 12;
pub(super) const ROOT_CONFINED_STDIO_GRANT: u8 = 13;
pub(super) const OUTPUT_DIRECTORY: &str = "/run/filament-proof-output";
pub(super) const WORKER_ABI: bool = cfg!(all(
    target_os = "linux",
    target_env = "gnu",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64"),
));
pub(super) const WORKER_FD_ENV: &str = "FILAMENT_ROOT_WORKER_FD";
