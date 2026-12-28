// SPDX-License-Identifier: AGPL-3.0-or-later
//! Candidate worker transport. Possession of this endpoint grants no proof credit.

use std::{
    io::{self, Write},
    num::NonZeroU64,
    os::unix::net::UnixStream,
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};

use filament_exact::{Stop, StopRecord, StorageBudget, StorageClass, StorageLease};

use crate::{
    memory::{ManagerStop, PreflightError, PreflightStop, ProofMemoryCeiling},
    proof::ProofBudget,
    root_worker_output::ProofOutputGrant,
    scope_gate_wire::{OUTPUT_ENDPOINT, WORKER_ABI, WORKER_ENDPOINT, WORKER_FD_ENV, WORKER_START},
};

/// Name set on the single worker exec. The private worker entry must set
/// close-on-exec on this descriptor before reading or spawning descendants.
pub const ROOT_WORKER_FD_ENV: &str = WORKER_FD_ENV;

/// Selects a same-binary entry that adopts the private worker endpoint before doing work.
pub struct RootWorkerCommand {
    pub(super) command: Command,
    pub(super) stdio: bool,
}

impl RootWorkerCommand {
    /// Identify a command whose selected internal entry takes the inherited endpoint.
    ///
    /// # Safety
    /// The arguments must select the caller's trusted private worker entry. That entry must
    /// adopt the endpoint and set close-on-exec before consuming input or spawning processes.
    #[allow(unsafe_code)] // Only the binary that owns the private dispatch can assert this contract.
    pub const unsafe fn for_private_entry(command: Command) -> Self {
        Self {
            command,
            stdio: false,
        }
    }

    /// Select a trusted private entry that takes the confined worker endpoint via stdin.
    /// The entry must call [`adopt_root_worker_stdio`] before using stdin or creating threads
    /// or descendants. Output and diagnostics continue to use stdout and stderr.
    pub const fn for_private_stdio_entry(command: Command) -> Self {
        Self {
            command,
            stdio: true,
        }
    }
}

/// Consume the inherited worker FD at private process entry and mark it close-on-exec.
/// Call before reading the command or starting any descendant. The returned stream
/// must remain private to the worker's transport.
///
/// # Safety
/// The descriptor must be the open, uniquely owned endpoint inherited from this
/// runner's gated worker exec. No other Rust owner may exist for the descriptor.
///
/// # Errors
/// Returns an error for a reserved FD, a failed close-on-exec change, or an
/// endpoint that is not a connected Unix stream.
#[allow(unsafe_code)] // The private entry transfers a raw inherited descriptor into Rust ownership.
pub unsafe fn adopt_root_worker_endpoint(fd: std::os::fd::RawFd) -> io::Result<UnixStream> {
    use rustix::io::{fcntl_getfd, fcntl_setfd, FdFlags};
    use std::os::fd::{FromRawFd, OwnedFd};

    if fd < 3 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "root worker endpoint is reserved",
        ));
    }
    // SAFETY: the private worker entry guarantees the inherited FD is open and uniquely owned.
    let owned = unsafe { OwnedFd::from_raw_fd(fd) };
    fcntl_setfd(&owned, fcntl_getfd(&owned)? | FdFlags::CLOEXEC)?;
    connected_worker_stream(owned)
}

/// Take the private confined entry's stdin as one duplex Unix stream.
/// Call at process entry before any other code reads stdin or creates threads or descendants.
/// Stdin is replaced with `/dev/null` before this function returns a stream.
///
/// # Errors
/// Returns an error if the worker transport ABI is unavailable, stdin cannot be
/// secured, or it is not a connected Unix stream.
pub fn adopt_root_worker_stdio() -> io::Result<UnixStream> {
    if !WORKER_ABI {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "root worker stdio ABI is unavailable",
        ));
    }
    use rustix::io::{fcntl_dupfd_cloexec, fcntl_getfd, fcntl_setfd, FdFlags};

    let stdin = io::stdin();
    fcntl_setfd(&stdin, fcntl_getfd(&stdin)? | FdFlags::CLOEXEC)?;
    let endpoint = fcntl_dupfd_cloexec(&stdin, 3)?;
    rustix::stdio::dup2_stdin(std::fs::File::open("/dev/null")?)?;
    connected_worker_stream(endpoint)
}

fn connected_worker_stream(owned: std::os::fd::OwnedFd) -> io::Result<UnixStream> {
    use rustix::net::{getpeername, sockopt::socket_type, AddressFamily, SocketType};

    if socket_type(&owned)? != SocketType::STREAM
        || !getpeername(&owned)?.is_some_and(|peer| peer.address_family() == AddressFamily::UNIX)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "root worker endpoint is not a connected Unix stream",
        ));
    }
    Ok(UnixStream::from(owned))
}

/// A reserved one-shot handoff tied to its original proof budget.
pub struct RootWorkerHandoff<'a> {
    pub(super) budget: &'a ProofBudget,
    pub(super) control: RootWorkerControl,
}

/// Wait for the sole supervisor endpoint without borrowing the launch loop.
pub struct RootWorkerActivation<'a> {
    budget: &'a ProofBudget,
    receiver: mpsc::Receiver<RootWorkerPeer>,
    abort: RootWorkerAbort,
}

/// A protocol failure requests cleanup without overwriting caller cancellation.
#[derive(Clone, Debug)]
pub struct RootWorkerAbort(Arc<AtomicBool>);

impl RootWorkerAbort {
    /// Ask the root monitor to tear down this candidate.
    pub fn request(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub(super) fn requested(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// The sole supervisor endpoint and the original budget's reserved host headroom.
#[derive(Debug)]
pub struct RootWorkerPeer {
    stream: UnixStream,
    headroom: RootWorkerHeadroom,
    confirmed_memory_ceiling: Option<ProofMemoryCeiling>,
}

/// Keep this with any live transport buffers or packets charged to its storage.
#[derive(Debug)]
pub struct RootWorkerHeadroom {
    shared: Arc<ReservedHeadroom>,
}

#[derive(Debug)]
struct ReservedHeadroom {
    storage: StorageBudget,
    _reserved: StorageLease,
}

/// One host allocation backed by the parent proof lease until it is dropped.
#[derive(Debug)]
#[must_use]
pub struct RootWorkerPacketLease {
    _packet: StorageLease,
    _headroom: Arc<ReservedHeadroom>,
}

impl RootWorkerHeadroom {
    /// Maximum simultaneous bytes assigned to this host transport.
    pub fn bound(&self) -> u64 {
        self.shared.storage.bound()
    }

    /// Reserve space before retaining a host buffer. Hold the returned lease
    /// with the buffer, including after the endpoint or headroom is dropped.
    ///
    /// # Errors
    /// Returns the storage denial when the host account has insufficient capacity.
    pub fn reserve(&self, bytes: u64) -> Result<RootWorkerPacketLease, Stop> {
        Ok(RootWorkerPacketLease {
            _packet: self.shared.storage.reserve(bytes)?,
            _headroom: Arc::clone(&self.shared),
        })
    }
}

impl RootWorkerPeer {
    /// Controller-confirmed physical root memory at trusted activation, when available.
    pub const fn confirmed_memory_ceiling(&self) -> Option<ProofMemoryCeiling> {
        self.confirmed_memory_ceiling
    }

    /// Transfer ownership to the supervisor transport. Keep the headroom
    /// alive through decoding and use of all retained transport data.
    pub fn into_parts(self) -> (UnixStream, RootWorkerHeadroom) {
        (self.stream, self.headroom)
    }
}

/// Why a candidate channel could not be reserved or activated.
#[derive(Debug)]
pub enum RootWorkerActivationError<'a> {
    /// Original cancellation, deadline or storage denial.
    Stopped(&'a StopRecord),
    /// The launch ended before it granted the worker endpoint.
    NotGranted,
    /// The channel owner requested abort.
    Aborted,
    /// Socket or platform setup failed.
    Channel(io::Error),
}

impl<'a> RootWorkerActivation<'a> {
    /// An independent handle for a protocol failure before or after activation.
    pub fn abort_handle(&self) -> RootWorkerAbort {
        self.abort.clone()
    }

    /// Wait without rebasing the proof deadline. Run this outside the launcher.
    /// A confined launch grants its peer only after the trusted waiter confirms kernel
    /// confinement and exec. An unconfined launch grants its peer after scope confirmation.
    ///
    /// # Errors
    /// Returns the first proof stop or a typed failure to activate the endpoint.
    pub fn wait(self) -> Result<RootWorkerPeer, RootWorkerActivationError<'a>> {
        loop {
            self.budget
                .poll()
                .map_err(RootWorkerActivationError::Stopped)?;
            if self.abort.requested() {
                return Err(RootWorkerActivationError::Aborted);
            }
            let wait = self
                .budget
                .deadline()
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(20));
            let received = self.receiver.recv_timeout(wait);
            self.budget
                .poll()
                .map_err(RootWorkerActivationError::Stopped)?;
            if self.abort.requested() {
                return Err(RootWorkerActivationError::Aborted);
            }
            match received {
                Ok(peer) => return Ok(peer),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(RootWorkerActivationError::NotGranted)
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn is_waiting(&self) -> bool {
        matches!(self.receiver.try_recv(), Err(mpsc::TryRecvError::Empty))
    }
}

impl ProofBudget {
    /// Reserve host transport memory before the candidate takes its hard child share.
    ///
    /// # Errors
    /// Before allocating the pair, returns the original proof stop or an unsupported-platform
    /// error. Socket setup errors preserve their operating-system source.
    pub fn prepare_root_worker(
        &self,
        host_bytes: NonZeroU64,
    ) -> Result<(RootWorkerHandoff<'_>, RootWorkerActivation<'_>), RootWorkerActivationError<'_>>
    {
        self.poll().map_err(RootWorkerActivationError::Stopped)?;
        if !WORKER_ABI {
            return Err(RootWorkerActivationError::Channel(io::Error::new(
                io::ErrorKind::Unsupported,
                "root worker endpoint ABI is unavailable",
            )));
        }
        let reserve = self
            .retain(host_bytes.get())
            .map_err(RootWorkerActivationError::Stopped)?;
        let (supervisor, worker) =
            UnixStream::pair().map_err(RootWorkerActivationError::Channel)?;
        let (sender, receiver) = mpsc::sync_channel(1);
        let abort = RootWorkerAbort(Arc::new(AtomicBool::new(false)));
        Ok((
            RootWorkerHandoff {
                budget: self,
                control: RootWorkerControl {
                    pending: Mutex::new(Some(Pending {
                        activation: PendingWorkerActivation {
                            supervisor: RootWorkerPeer {
                                stream: supervisor,
                                confirmed_memory_ceiling: None,
                                headroom: RootWorkerHeadroom {
                                    shared: Arc::new(ReservedHeadroom {
                                        storage: StorageBudget::new(
                                            StorageClass::Workspace,
                                            host_bytes.get(),
                                        ),
                                        _reserved: reserve,
                                    }),
                                },
                            },
                            sender,
                            abort: abort.clone(),
                        },
                        worker,
                    })),
                    abort: abort.clone(),
                    confined: false,
                    stdio: false,
                    output: None,
                },
            },
            RootWorkerActivation {
                budget: self,
                receiver,
                abort,
            },
        ))
    }
}

#[derive(Debug)]
pub(super) struct RootWorkerControl {
    pending: Mutex<Option<Pending>>,
    pub(super) abort: RootWorkerAbort,
    pub(super) confined: bool,
    pub(super) stdio: bool,
    pub(super) output: Option<ProofOutputGrant>,
}

#[derive(Debug)]
struct Pending {
    activation: PendingWorkerActivation,
    worker: UnixStream,
}

#[derive(Debug)]
pub(super) struct PendingWorkerActivation {
    supervisor: RootWorkerPeer,
    sender: mpsc::SyncSender<RootWorkerPeer>,
    abort: RootWorkerAbort,
}

impl PendingWorkerActivation {
    fn send(self) -> io::Result<()> {
        self.sender
            .try_send(self.supervisor)
            .map_err(|_| io::Error::other("root worker supervisor declined activation"))
    }

    pub(super) fn publish_confined(
        mut self,
        stop: ManagerStop<'_>,
        ceiling: Option<ProofMemoryCeiling>,
    ) -> Result<(), PreflightError> {
        stop.check().map_err(PreflightError::Stop)?;
        if self.abort.requested() {
            return Err(PreflightError::Stop(PreflightStop::WorkerAborted));
        }
        self.supervisor.confirmed_memory_ceiling = ceiling;
        let abort = self.abort.clone();
        self.send().map_err(|_| {
            abort.request();
            PreflightError::Stop(PreflightStop::WorkerAborted)
        })
    }
}

impl RootWorkerControl {
    pub(super) fn grant(
        &self,
        mut gate: &UnixStream,
        stop: ManagerStop<'_>,
    ) -> Result<Option<PendingWorkerActivation>, PreflightError> {
        let Pending { activation, worker } =
            self.pending.lock().unwrap().take().ok_or_else(|| {
                PreflightError::Host(io::Error::other("root worker endpoint already consumed"))
            })?;
        stop.check().map_err(PreflightError::Stop)?;
        self.check_abort()?;
        if self.confined != self.output.is_some() {
            return Err(PreflightError::Host(io::Error::other(
                "proof output authority does not match worker mode",
            )));
        }
        send_descriptor(gate, &worker, WORKER_ENDPOINT).map_err(PreflightError::Host)?;
        drop(worker);
        if let Some(output) = &self.output {
            let directory = output.empty_descriptor().map_err(PreflightError::Host)?;
            send_descriptor(gate, directory, OUTPUT_ENDPOINT).map_err(PreflightError::Host)?;
        }
        stop.check().map_err(PreflightError::Stop)?;
        self.check_abort()?;
        let activation = if self.confined {
            Some(activation)
        } else {
            activation.send().map_err(PreflightError::Host)?;
            None
        };
        stop.check().map_err(PreflightError::Stop)?;
        self.check_abort()?;
        gate.write_all(&[WORKER_START])
            .map_err(PreflightError::Host)?;
        Ok(activation)
    }

    fn check_abort(&self) -> Result<(), PreflightError> {
        if self.abort.requested() {
            return Err(PreflightError::Stop(PreflightStop::WorkerAborted));
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn send_descriptor(
    gate: &UnixStream,
    descriptor: impl std::os::fd::AsFd,
    token: u8,
) -> io::Result<()> {
    use rustix::net::{sendmsg, SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
    use std::{io::IoSlice, mem::MaybeUninit};

    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    let rights = [descriptor.as_fd()];
    if !control.push(SendAncillaryMessage::ScmRights(&rights)) {
        return Err(io::Error::other(
            "root worker ancillary buffer is insufficient",
        ));
    }
    let count = sendmsg(
        gate,
        &[IoSlice::new(&[token])],
        &mut control,
        SendFlags::NOSIGNAL,
    )?;
    if count != 1 {
        return Err(io::Error::other(
            "root worker endpoint grant was incomplete",
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn send_descriptor(_: &UnixStream, _: impl std::os::fd::AsFd, _: u8) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "root worker endpoint ABI is unavailable",
    ))
}
