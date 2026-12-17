/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

//! The builds a project's workers make parts in. Each worker gets the next attempt of the
//! checkout's random epoch, so no two workers of one checkout give two parts the same key.

use std::fs;
use std::fs::OpenOptions;
use std::io;
use std::io::Write;
use std::path::Path;

use serde::Deserialize;
use serde::Serialize;

const FILE: &str = ".golf/part-builds.json";
const LOCK: &str = ".golf/part-builds.lock";

/// The environment variable that gives a worker its build, as 48 lowercase hex digits.
pub const ENV: &str = "GOLF_PART_BUILD";

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Allocator {
    /// 32 lowercase hex digits.
    epoch: String,
    /// The attempt the next worker gets.
    next: u64,
    /// The checkout folder the epoch belongs to; a copy of the folder elsewhere starts its own.
    checkout: String,
}

/// Reserves the next build of the checkout at `root`, as 48 lowercase hex digits. Starts a fresh
/// random epoch where the checkout has none, or where its file was made for another folder.
pub fn reserve(root: &Path) -> io::Result<String> {
    fs::create_dir_all(root.join(".golf"))?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join(LOCK))?;
    lock.lock()?;
    let checkout = checkout(root)?;
    let saved = match fs::read(root.join(FILE)) {
        Ok(bytes) => serde_json::from_slice::<Allocator>(&bytes).ok(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let (epoch, attempt) = match saved {
        Some(saved)
            if saved.checkout == checkout
                && valid_epoch(&saved.epoch)
                && saved.next != u64::MAX =>
        {
            (saved.epoch, saved.next)
        }
        _ => (fresh_epoch()?, 0),
    };
    let next = Allocator {
        epoch: epoch.clone(),
        next: attempt + 1,
        checkout,
    };
    let mut file = tempfile::NamedTempFile::new_in(root.join(".golf"))?;
    serde_json::to_writer_pretty(&mut file, &next)?;
    file.write_all(b"\n")?;
    file.as_file().sync_all()?;
    file.persist(root.join(FILE)).map_err(|e| e.error)?;
    // A rename is durable only once its folder is synced: a crash before that could bring back
    // the old file, and with it an attempt a worker already has.
    #[cfg(unix)]
    fs::File::open(root.join(".golf"))?.sync_all()?;
    Ok(format!("{epoch}{attempt:016x}"))
}

/// Returns a random build ID without changing the project's allocator.
pub fn transient() -> io::Result<String> {
    Ok(format!("{}{:016x}", fresh_epoch()?, 0))
}

fn valid_epoch(epoch: &str) -> bool {
    epoch.len() == 32
        && epoch
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        && epoch.bytes().any(|b| b != b'0')
}

fn fresh_epoch() -> io::Result<String> {
    loop {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(io::Error::other)?;
        let epoch = u128::from_le_bytes(bytes);
        if epoch != 0 {
            return Ok(format!("{epoch:032x}"));
        }
    }
}

/// The folder's full path, and on Unix its device and inode, which a copy does not keep. On
/// Linux also the boot id, which machines started from one snapshot of the folder do not share.
fn checkout(root: &Path) -> io::Result<String> {
    let path = fs::canonicalize(root)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(&path)?;
        let boot = boot_id().unwrap_or_default();
        Ok(format!(
            "{boot}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            path.display()
        ))
    }
    #[cfg(not(unix))]
    Ok(path.display().to_string())
}

#[cfg(target_os = "linux")]
fn boot_id() -> Option<String> {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|id| id.trim().to_owned())
}

#[cfg(all(unix, not(target_os = "linux")))]
fn boot_id() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attempt(build: &str) -> u64 {
        u64::from_str_radix(&build[32..], 16).expect("16 hex digits of attempt")
    }

    #[test]
    fn each_reservation_takes_the_next_attempt_of_one_epoch() {
        let dir = tempfile::tempdir().expect("a project folder");
        let first = reserve(dir.path()).expect("a build");
        let second = reserve(dir.path()).expect("a second build");
        assert_eq!(first.len(), 48);
        assert_eq!(first[..32], second[..32]);
        assert_eq!((attempt(&first), attempt(&second)), (0, 1));
    }

    #[test]
    fn transient_builds_leave_the_allocator_unchanged() {
        let dir = tempfile::tempdir().expect("a project folder");
        let first = transient().expect("a scratch build");
        assert_eq!(first.len(), 48);
        assert!(!dir.path().join(".golf").exists());
        let reserved = reserve(dir.path()).expect("a persistent build");
        let before = fs::read(dir.path().join(FILE)).expect("saved allocator");
        let second = transient().expect("another scratch build");
        assert_ne!(first, second);
        assert_ne!(reserved, second);
        assert_eq!(
            fs::read(dir.path().join(FILE)).expect("unchanged allocator"),
            before
        );
    }

    #[test]
    fn a_copied_checkout_starts_its_own_epoch() {
        let top = tempfile::tempdir().expect("a folder for two checkouts");
        let original = top.path().join("original");
        let copy = top.path().join("copy");
        fs::create_dir_all(original.join(".golf")).expect("the original checkout");
        let first = reserve(&original).expect("a build in the original");
        fs::create_dir_all(copy.join(".golf")).expect("the copy");
        fs::copy(original.join(FILE), copy.join(FILE)).expect("the allocator copied with the tree");
        let copied = reserve(&copy).expect("a build in the copy");
        let again = reserve(&original).expect("another build in the original");
        assert_ne!(copied[..32], first[..32]);
        assert_eq!(attempt(&copied), 0);
        assert_eq!(
            (again[..32].to_owned(), attempt(&again)),
            (first[..32].to_owned(), 1)
        );
    }

    #[test]
    fn a_reservation_that_cannot_be_written_fails() {
        let dir = tempfile::tempdir().expect("a project folder");
        fs::write(dir.path().join(".golf"), b"a file where the folder goes").expect("a file");
        let error = reserve(dir.path()).expect_err("no folder for the allocator");
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    }

    #[test]
    fn an_unreadable_allocator_gives_a_fresh_epoch() {
        let dir = tempfile::tempdir().expect("a project folder");
        let first = reserve(dir.path()).expect("a build");
        fs::write(dir.path().join(FILE), b"not json").expect("a broken allocator");
        let next = reserve(dir.path()).expect("a build after the break");
        assert_ne!(next[..32], first[..32]);
        assert_eq!(attempt(&next), 0);
    }
}
