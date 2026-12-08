/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

use std::io;
use std::io::Read;
use std::io::Write;
use std::net::Shutdown;
use std::net::TcpStream;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub(super) enum Stream {
    Tcp(TcpStream),
    #[cfg(unix)]
    Unix(UnixStream),
}

impl Stream {
    pub fn try_clone(&self) -> io::Result<Self> {
        match self {
            Self::Tcp(s) => s.try_clone().map(Self::Tcp),
            #[cfg(unix)]
            Self::Unix(s) => s.try_clone().map(Self::Unix),
        }
    }
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_read_timeout(timeout),
            #[cfg(unix)]
            Self::Unix(s) => s.set_read_timeout(timeout),
        }
    }
    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.set_write_timeout(timeout),
            #[cfg(unix)]
            Self::Unix(s) => s.set_write_timeout(timeout),
        }
    }
    pub fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.shutdown(how),
            #[cfg(unix)]
            Self::Unix(s) => s.shutdown(how),
        }
    }
}
impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.read(buf),
            #[cfg(unix)]
            Self::Unix(s) => s.read(buf),
        }
    }
}
impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.write(buf),
            #[cfg(unix)]
            Self::Unix(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Tcp(s) => s.flush(),
            #[cfg(unix)]
            Self::Unix(s) => s.flush(),
        }
    }
}

// Held calls need more than a matching network namespace: the process must also have
// unrestricted seccomp and no-new-privileges state, the same user, mount and PID namespaces,
// security label and cgroup. A missing cgroup refuses the call.
#[cfg(target_os = "linux")]
pub(super) fn caller_allowed(stream: &Stream) -> io::Result<bool> {
    let Stream::Unix(peer) = stream else {
        return Ok(false);
    };
    let cred = rustix::net::sockopt::socket_peercred(peer)?;
    if cred.uid != rustix::process::geteuid() {
        return Ok(false);
    }
    let pid = cred.pid.as_raw_nonzero().get();
    let namespaces = |process: &str| -> io::Result<Vec<std::path::PathBuf>> {
        ["net", "user", "mnt", "pid"]
            .into_iter()
            .map(|name| std::fs::read_link(format!("/proc/{process}/ns/{name}")))
            .collect()
    };
    let peer_ns = namespaces(&pid.to_string())?;
    let self_ns = namespaces("self")?;
    let same = matches_boundary(&peer_ns, &self_ns);
    let peer_status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    let self_status = std::fs::read_to_string("/proc/self/status")?;
    let unrestricted = |status: &str| {
        status.lines().any(|l| l == "Seccomp:\t0") && status.lines().any(|l| l == "NoNewPrivs:\t0")
    };
    let same_label = matches_security_label(
        std::fs::read(format!("/proc/{pid}/attr/current")),
        std::fs::read("/proc/self/attr/current"),
    );
    let same_cgroup = matches_cgroup(
        std::fs::read(format!("/proc/{pid}/cgroup")),
        std::fs::read("/proc/self/cgroup"),
    );
    Ok(same
        && unrestricted(&peer_status)
        && unrestricted(&self_status)
        && same_label
        && same_cgroup)
}

#[cfg(target_os = "linux")]
fn matches_boundary(peer: &[std::path::PathBuf], server: &[std::path::PathBuf]) -> bool {
    peer.len() == 4 && peer == server
}

#[cfg(target_os = "linux")]
fn matches_cgroup(peer: io::Result<Vec<u8>>, server: io::Result<Vec<u8>>) -> bool {
    matches!((peer, server), (Ok(peer), Ok(server)) if peer == server)
}

#[cfg(target_os = "linux")]
fn matches_security_label(peer: io::Result<Vec<u8>>, server: io::Result<Vec<u8>>) -> bool {
    match (peer, server) {
        (Ok(peer), Ok(server)) => peer == server,
        // Linux returns EINVAL when no security module provides process attributes.
        (Err(peer), Err(server)) => {
            peer.raw_os_error() == Some(rustix::io::Errno::INVAL.raw_os_error())
                && server.raw_os_error() == Some(rustix::io::Errno::INVAL.raw_os_error())
        }
        _ => false,
    }
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use super::matches_boundary;
    use super::matches_cgroup;
    use super::matches_security_label;

    #[test]
    fn held_call_accepts_matching_or_unsupported_security_labels() {
        let label = b"unconfined".to_vec();
        assert!(matches_security_label(Ok(label.clone()), Ok(label.clone())));
        assert!(!matches_security_label(
            Ok(label.clone()),
            Ok(b"confined".to_vec())
        ));
        let unsupported = || {
            Err(io::Error::from_raw_os_error(
                rustix::io::Errno::INVAL.raw_os_error(),
            ))
        };
        assert!(matches_security_label(unsupported(), unsupported()));
        assert!(!matches_security_label(unsupported(), Ok(label.clone())));
        assert!(!matches_security_label(Ok(label), unsupported()));
        [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::NotFound,
            io::ErrorKind::Other,
        ]
        .into_iter()
        .for_each(|kind| {
            assert!(!matches_security_label(Err(kind.into()), Err(kind.into())));
            assert!(!matches_security_label(Err(kind.into()), unsupported()));
            assert!(!matches_security_label(unsupported(), Err(kind.into())));
        });
    }
    #[test]
    fn held_call_requires_matching_readable_cgroups() {
        let peer = b"0::/user.slice/session-1".to_vec();
        let server = b"0::/user.slice/session-2".to_vec();
        assert!(matches_cgroup(Ok(peer.clone()), Ok(peer.clone())));
        assert!(!matches_cgroup(Ok(peer.clone()), Ok(server)));
        assert!(!matches_cgroup(
            Err(io::Error::other("peer unavailable")),
            Ok(peer.clone())
        ));
        assert!(!matches_cgroup(
            Ok(peer),
            Err(io::Error::other("server unavailable"))
        ));
    }

    #[test]
    fn different_network_or_user_namespace_is_refused() {
        let server: Vec<_> = ["net:[1]", "user:[2]", "mnt:[3]", "pid:[4]"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let mut peer = server.clone();
        assert!(matches_boundary(&peer, &server));
        peer[0] = "net:[5]".into();
        assert!(!matches_boundary(&peer, &server));
        peer = server.clone();
        peer[1] = "user:[5]".into();
        assert!(!matches_boundary(&peer, &server));
    }
}
