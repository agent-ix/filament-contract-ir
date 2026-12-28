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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(super) enum BootstrapStage {
    Transport = 1,
    Authority,
    Namespaces,
    IdentityMap,
    MountInventory,
    OutputClone,
    Devices,
    PrivateRunMount,
    HostMounts,
    OutputMount,
    ScratchMount,
    LandlockRules,
    Spawn,
    ChildProc,
    ChildSecureBits,
    ChildPrivileges,
    ChildCapabilities,
    ChildLandlock,
    ChildDescriptors,
    ChildSeccomp,
}

impl BootstrapStage {
    #[allow(dead_code)] // Decoded by the supervisor and the embedded waiter's spawn path.
    fn decode(byte: u8) -> Option<Self> {
        use BootstrapStage::*;
        let stages = [
            Transport,
            Authority,
            Namespaces,
            IdentityMap,
            MountInventory,
            OutputClone,
            Devices,
            PrivateRunMount,
            HostMounts,
            OutputMount,
            ScratchMount,
            LandlockRules,
            Spawn,
            ChildProc,
            ChildSecureBits,
            ChildPrivileges,
            ChildCapabilities,
            ChildLandlock,
            ChildDescriptors,
            ChildSeccomp,
        ];
        byte.checked_sub(1)
            .and_then(|index| stages.get(usize::from(index)))
            .copied()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct BootstrapFailure {
    pub(super) stage: BootstrapStage,
    cause: BootstrapCause,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BootstrapCause {
    Os(u16),
    Unsupported,
    InvalidData,
    Other,
}

impl BootstrapFailure {
    #[allow(dead_code)] // Constructed by the embedded waiter.
    pub(super) fn at(stage: BootstrapStage, error: &std::io::Error) -> Self {
        use std::io::ErrorKind;
        let cause = match error
            .raw_os_error()
            .and_then(|code| u16::try_from(code).ok())
        {
            Some(code @ 1..=4095) => BootstrapCause::Os(code),
            _ => match error.kind() {
                ErrorKind::Unsupported => BootstrapCause::Unsupported,
                ErrorKind::InvalidData | ErrorKind::InvalidInput => BootstrapCause::InvalidData,
                _ => BootstrapCause::Other,
            },
        };
        Self { stage, cause }
    }

    #[allow(dead_code)] // Encoded by the embedded waiter.
    pub(super) fn encode(self) -> [u8; 4] {
        let (cause, errno) = match self.cause {
            BootstrapCause::Os(code) => (0, code),
            BootstrapCause::Unsupported => (1, 0),
            BootstrapCause::InvalidData => (2, 0),
            BootstrapCause::Other => (3, 0),
        };
        let [low, high] = errno.to_le_bytes();
        [self.stage as u8, cause, low, high]
    }

    pub(super) fn decode([stage, cause, low, high]: [u8; 4]) -> Option<Self> {
        let cause = match (cause, u16::from_le_bytes([low, high])) {
            (0, code @ 1..=4095) => BootstrapCause::Os(code),
            (1, 0) => BootstrapCause::Unsupported,
            (2, 0) => BootstrapCause::InvalidData,
            (3, 0) => BootstrapCause::Other,
            _ => return None,
        };
        Some(Self {
            stage: BootstrapStage::decode(stage)?,
            cause,
        })
    }

    pub(super) fn error(self) -> std::io::Error {
        use std::io::{Error, ErrorKind};
        match self.cause {
            BootstrapCause::Os(code) => Error::from_raw_os_error(i32::from(code)),
            BootstrapCause::Unsupported => {
                Error::new(ErrorKind::Unsupported, "confinement facility unavailable")
            }
            BootstrapCause::InvalidData => {
                Error::new(ErrorKind::InvalidData, "invalid confinement evidence")
            }
            BootstrapCause::Other => Error::other("confinement check failed"),
        }
    }

    #[allow(dead_code)] // The supervisor adds context without changing the underlying cause.
    pub(super) fn diagnostic(self) -> std::io::Error {
        let error = self.error();
        std::io::Error::new(
            error.kind(),
            format!(
                "proof worker confinement failed at {:?}: {error}",
                self.stage
            ),
        )
    }
}
