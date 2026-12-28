// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

#[derive(Debug)]
pub(super) struct ProofOutputRoot {
    path: PathBuf,
    claimed: AtomicBool,
    #[cfg(target_os = "linux")]
    parent: File,
    #[cfg(target_os = "linux")]
    directory: File,
}

impl ProofOutputRoot {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn claim(self: &Arc<Self>) -> io::Result<ProofOutputGrant> {
        self.claimed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| {
                io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "proof output was already granted",
                )
            })?;
        self.empty_descriptor()?;
        Ok(ProofOutputGrant(Arc::clone(self)))
    }
}

#[derive(Debug)]
pub(super) struct ProofOutputGrant(Arc<ProofOutputRoot>);

impl ProofOutputGrant {
    pub(super) fn empty_descriptor(&self) -> io::Result<&File> {
        self.0.empty_descriptor()
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use rustix::fs::{
        mkdirat, open, openat, statat, unlinkat, AtFlags, FileType, Mode, OFlags, Stat,
    };
    use std::{
        fs,
        io::Read,
        os::{fd::AsRawFd, unix::fs::MetadataExt},
    };

    const FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    fn invalid(detail: &str) -> io::Error {
        io::Error::new(io::ErrorKind::InvalidInput, detail)
    }

    fn identity(directory: &File) -> io::Result<(u64, u64)> {
        let status = directory.metadata()?;
        Ok((status.dev(), status.ino()))
    }

    fn cleanup_failed_create(parent: &File, name: &str, created: &Stat) {
        if let Ok(entry) = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            if FileType::from_raw_mode(entry.st_mode) == FileType::Directory
                && (entry.st_dev, entry.st_ino) == (created.st_dev, created.st_ino)
            {
                // The staging parent is supervisor-controlled. Remove only the same empty
                // directory entry, without following links or removing any contents.
                let _ = unlinkat(parent, name, AtFlags::REMOVEDIR);
            }
        }
    }

    fn check_mount(directory: &File) -> io::Result<()> {
        let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", directory.as_raw_fd()))?;
        let id = info
            .lines()
            .find_map(|line| line.strip_prefix("mnt_id:\t"))
            .ok_or_else(|| invalid("proof output staging mount identity is unavailable"))?;
        let mut mounts = String::new();
        File::open("/proc/self/mountinfo")?
            .take((1 << 20) + 1)
            .read_to_string(&mut mounts)?;
        if mounts.len() > 1 << 20 {
            return Err(invalid(
                "proof output staging mount table exceeded its limit",
            ));
        }
        for line in mounts.lines() {
            let mut fields = line.split_ascii_whitespace();
            if fields.next() == Some(id) && fields.nth(2) == Some("/") {
                return Ok(());
            }
        }
        Err(invalid(
            "proof output staging uses an unverified mount subtree",
        ))
    }

    impl ProofOutputRoot {
        pub(crate) fn create(staging: &Path, protected: &[PathBuf]) -> io::Result<Self> {
            let staging = fs::canonicalize(staging)?;
            let parent = File::from(open(&staging, FLAGS, Mode::empty())?);
            check_mount(&parent)?;
            let status = parent.metadata()?;
            let uid = rustix::process::geteuid().as_raw();
            if (status.uid() != uid && status.uid() != 0)
                || (status.mode() & 0o022 != 0 && status.mode() & 0o1000 == 0)
            {
                return Err(invalid(
                    "proof output staging parent does not protect its entries",
                ));
            }
            let protected = protected
                .iter()
                .map(|path| {
                    if staging.starts_with(path) {
                        return Err(invalid("proof output staging overlaps a read-only root"));
                    }
                    identity(&File::from(open(path, FLAGS, Mode::empty())?))
                })
                .collect::<io::Result<Vec<_>>>()?;
            let mut ancestor = parent.try_clone()?;
            loop {
                let current = identity(&ancestor)?;
                if protected.contains(&current) {
                    return Err(invalid("proof output staging aliases a read-only root"));
                }
                ancestor = File::from(openat(&ancestor, "..", FLAGS, Mode::empty())?);
                if identity(&ancestor)? == current {
                    break;
                }
            }
            let mut random = [0; 16];
            File::open("/dev/urandom")?.read_exact(&mut random)?;
            let name = format!("filament-proof-{:032x}", u128::from_ne_bytes(random));
            mkdirat(&parent, name.as_str(), Mode::RUSR | Mode::WUSR | Mode::XUSR)?;
            let created = statat(&parent, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)?;
            let result = (|| {
                let directory = File::from(openat(&parent, name.as_str(), FLAGS, Mode::empty())?);
                if identity(&directory)? != (created.st_dev, created.st_ino) {
                    return Err(invalid("proof output directory changed at creation"));
                }
                let root = Self {
                    path: staging.join(&name),
                    claimed: AtomicBool::new(false),
                    parent: parent.try_clone()?,
                    directory,
                };
                root.empty_descriptor()?;
                Ok(root)
            })();
            if result.is_err() {
                cleanup_failed_create(&parent, &name, &created);
            }
            result
        }

        pub(crate) fn verify(&self) -> io::Result<()> {
            let name = self.path.file_name().expect("fresh output has a leaf name");
            let entry = File::from(openat(&self.parent, name, FLAGS, Mode::empty())?);
            let named = File::from(open(&self.path, FLAGS, Mode::empty())?);
            let status = self.directory.metadata()?;
            let expected = (status.dev(), status.ino());
            if status.uid() != rustix::process::geteuid().as_raw()
                || status.mode() & 0o7777 != 0o700
                || identity(&entry)? != expected
                || identity(&named)? != expected
            {
                return Err(invalid("proof output directory was replaced"));
            }
            Ok(())
        }

        pub(super) fn empty_descriptor(&self) -> io::Result<&File> {
            self.verify()?;
            let descriptor = format!("/proc/self/fd/{}", self.directory.as_raw_fd());
            if fs::read_dir(descriptor)?.next().transpose()?.is_some() {
                return Err(invalid("proof output directory is no longer empty"));
            }
            Ok(&self.directory)
        }
    }
}

#[cfg(not(target_os = "linux"))]
impl ProofOutputRoot {
    pub(super) fn create(_: &Path, _: &[PathBuf]) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "proof output authority requires Linux",
        ))
    }

    pub(super) fn verify(&self) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "proof output authority requires Linux",
        ))
    }

    pub(super) fn empty_descriptor(&self) -> io::Result<&File> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "proof output authority requires Linux",
        ))
    }
}
