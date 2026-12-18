/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::fs;
use std::io::Read;
use std::io::Write;
use std::io::{self};
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

#[cfg(unix)]
use rustix::fs::AtFlags;
#[cfg(unix)]
use rustix::fs::Mode;
#[cfg(unix)]
use rustix::fs::OFlags;
#[cfg(unix)]
use rustix::fs::{self as rfs};

pub(crate) struct FileStatus {
    pub(crate) regular: bool,
    pub(crate) symlink: bool,
    pub(crate) modified: Option<SystemTime>,
    /// Whether this process's user owns the file; always true where the system has no owners.
    pub(crate) own: bool,
    #[cfg(unix)]
    pub(crate) identity: (u64, u64),
    #[cfg(not(unix))]
    pub(crate) length: u64,
}

pub(crate) struct Folder {
    #[cfg(unix)]
    file: fs::File,
    // Windows uses paths because these openat-style operations are not available here.
    path: PathBuf,
}

impl Folder {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        #[cfg(unix)]
        let file = fs::File::from(rfs::openat(
            rfs::CWD,
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        #[cfg(not(unix))]
        if !path.is_dir() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "folder not found"));
        }
        Ok(Self {
            #[cfg(unix)]
            file,
            path: path.canonicalize()?,
        })
    }

    pub(crate) fn child(&self, name: &str) -> io::Result<Self> {
        #[cfg(unix)]
        {
            let file = fs::File::from(rfs::openat(
                &self.file,
                name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )?);
            Ok(Self {
                file,
                path: self.path.join(name),
            })
        }
        #[cfg(not(unix))]
        Self::open(&self.path.join(name))
    }

    pub(crate) fn create_child(&self, name: &str) -> io::Result<Self> {
        #[cfg(unix)]
        match rfs::mkdirat(&self.file, name, Mode::RUSR | Mode::WUSR | Mode::XUSR) {
            Ok(()) => {}
            Err(rustix::io::Errno::EXIST) => {}
            Err(error) => return Err(error.into()),
        }
        #[cfg(not(unix))]
        fs::create_dir_all(self.path.join(name))?;
        self.child(name)
    }

    pub(crate) fn open_file(&self, name: &str, create: bool) -> io::Result<fs::File> {
        #[cfg(unix)]
        {
            let mut flags = OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            if create {
                flags |= OFlags::CREATE;
            }
            Ok(fs::File::from(rfs::openat(
                &self.file,
                name,
                flags,
                Mode::RUSR | Mode::WUSR,
            )?))
        }
        #[cfg(not(unix))]
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(create)
            .open(self.path.join(name))
    }

    pub(crate) fn create_file(&self, name: &str) -> io::Result<fs::File> {
        #[cfg(unix)]
        return Ok(fs::File::from(rfs::openat(
            &self.file,
            name,
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )?));
        #[cfg(not(unix))]
        return fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(self.path.join(name));
    }

    pub(crate) fn open_read(&self, name: &str) -> io::Result<fs::File> {
        #[cfg(unix)]
        return Ok(fs::File::from(rfs::openat(
            &self.file,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?));
        #[cfg(not(unix))]
        return fs::File::open(self.path.join(name));
    }

    pub(crate) fn read_file(&self, name: &str) -> io::Result<Vec<u8>> {
        let mut file = self.open_read(name)?;
        if !file.metadata()?.is_file() {
            return Err(io::Error::other("not a regular file"));
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    pub(crate) fn status(&self, name: &str) -> io::Result<FileStatus> {
        #[cfg(unix)]
        {
            let stat = rfs::statat(&self.file, name, AtFlags::SYMLINK_NOFOLLOW)?;
            let kind = rfs::FileType::from_raw_mode(stat.st_mode);
            Ok(FileStatus {
                regular: kind == rfs::FileType::RegularFile,
                symlink: kind == rfs::FileType::Symlink,
                modified: u64::try_from(stat.st_mtime).ok().map(|seconds| {
                    SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds)
                }),
                own: stat.st_uid == rustix::process::getuid().as_raw(),
                // `dev_t` differs between systems; std's `MetadataExt::dev` gives it as `u64` too.
                identity: (stat.st_dev as _, stat.st_ino),
            })
        }
        #[cfg(not(unix))]
        {
            let meta = fs::symlink_metadata(self.path.join(name))?;
            Ok(FileStatus {
                regular: meta.is_file(),
                symlink: meta.file_type().is_symlink(),
                modified: meta.modified().ok(),
                own: true,
                length: meta.len(),
            })
        }
    }

    pub(crate) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        #[cfg(unix)]
        rfs::renameat(&self.file, from, &self.file, to)?;
        #[cfg(not(unix))]
        fs::rename(self.path.join(from), self.path.join(to))?;
        Ok(())
    }

    pub(crate) fn rename_new(&self, from: &str, to: &str) -> io::Result<()> {
        #[cfg(unix)]
        rfs::renameat_with(
            &self.file,
            from,
            &self.file,
            to,
            rfs::RenameFlags::NOREPLACE,
        )?;
        #[cfg(not(unix))]
        {
            if self.status(to).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "log aside already exists",
                ));
            }
            self.rename(from, to)?;
        }
        Ok(())
    }

    pub(crate) fn remove(&self, name: &str) -> io::Result<()> {
        #[cfg(unix)]
        rfs::unlinkat(&self.file, name, AtFlags::empty())?;
        #[cfg(not(unix))]
        fs::remove_file(self.path.join(name))?;
        Ok(())
    }

    pub(crate) fn write_temp(&self, name: &str, bytes: &[u8]) -> io::Result<()> {
        #[cfg(unix)]
        {
            let fd = rfs::openat(
                &self.file,
                name,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )?;
            let mut file = fs::File::from(fd);
            file.write_all(bytes)?;
            file.sync_all()
        }
        #[cfg(not(unix))]
        {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.path.join(name))?;
            file.write_all(bytes)?;
            file.sync_all()
        }
    }

    pub(crate) fn sync(&self) -> io::Result<()> {
        #[cfg(unix)]
        self.file.sync_all()?;
        Ok(())
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }

    /// The folder's own metadata.
    pub(crate) fn metadata(&self) -> io::Result<fs::Metadata> {
        #[cfg(unix)]
        return self.file.metadata();
        #[cfg(not(unix))]
        return fs::metadata(&self.path);
    }

    pub(crate) fn try_clone(&self) -> io::Result<Self> {
        Ok(Self {
            #[cfg(unix)]
            file: self.file.try_clone()?,
            path: self.path.clone(),
        })
    }

    /// The names in the folder that are UTF-8, as the system lists them.
    pub(crate) fn names(&self) -> io::Result<Vec<String>> {
        #[cfg(unix)]
        return rfs::Dir::read_from(&self.file)?
            .filter_map(|entry| match entry {
                Ok(entry) => entry
                    .file_name()
                    .to_str()
                    .ok()
                    .filter(|name| !matches!(*name, "." | ".."))
                    .map(|name| Ok(name.to_owned())),
                Err(error) => Some(Err(error.into())),
            })
            .collect();
        #[cfg(not(unix))]
        return fs::read_dir(&self.path)?
            .filter_map(|entry| match entry {
                Ok(entry) => entry.file_name().into_string().ok().map(Ok),
                Err(error) => Some(Err(error)),
            })
            .collect();
    }
}
