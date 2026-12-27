//! Tokens shared by the parent and the embedded waiter on their private socket.

pub(super) const READY: u8 = 1;
pub(super) const GRANT: u8 = 2;
pub(super) const READY_MESSAGE_LEN: usize = 1 + std::mem::size_of::<u32>();
pub(super) const ROOT_GRANT: u8 = 3;
pub(super) const TARGET_STATUS: u8 = 4;
pub(super) const RELEASE: u8 = 5;
pub(super) const TARGET_STATUS_LEN: usize = 1 + std::mem::size_of::<i32>();
