// SPDX-License-Identifier: AGPL-3.0-only
//! The gateway's listener and streams. In production it listens on a `0600` unix socket that
//! `tailscale serve unix:...` proxies to, so there is no TCP port for any local process to
//! find. Development may use loopback TCP; the address is refused unless it is loopback.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Listen {
    Unix(PathBuf),
    Tcp(SocketAddr),
}

impl Listen {
    /// `unix:/path` or `tcp:127.0.0.1:8787`. A TCP address must be loopback.
    pub(crate) fn parse(s: &str) -> Result<Listen, String> {
        if let Some(p) = s.strip_prefix("unix:") {
            return Ok(Listen::Unix(p.into()));
        }
        if let Some(a) = s.strip_prefix("tcp:") {
            let a: SocketAddr = a.parse().map_err(|e| format!("bad address {a:?}: {e}"))?;
            let loopback = match a.ip() {
                std::net::IpAddr::V4(v) => v == Ipv4Addr::LOCALHOST,
                std::net::IpAddr::V6(v) => v == Ipv6Addr::LOCALHOST,
            };
            if !loopback {
                return Err(format!(
                    "{a} is not loopback: the gateway never listens on a network address"
                ));
            }
            return Ok(Listen::Tcp(a));
        }
        Err("listen must be unix:/path or tcp:127.0.0.1:PORT".to_owned())
    }
}

pub(crate) enum Listener {
    Unix(UnixListener),
    Tcp(TcpListener),
}

impl Listener {
    pub(crate) fn bind(l: &Listen) -> io::Result<Listener> {
        match l {
            Listen::Unix(p) => {
                if let Some(dir) = p.parent() {
                    crate::store::private_dir(dir)?;
                }
                // A stale socket from a dead gateway; a live one is refused by connect.
                if p.exists() {
                    if UnixStream::connect(p).is_ok() {
                        return Err(io::Error::new(
                            io::ErrorKind::AddrInUse,
                            "a gateway is already listening there",
                        ));
                    }
                    std::fs::remove_file(p)?;
                }
                let l = UnixListener::bind(p)?;
                std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600))?;
                Ok(Listener::Unix(l))
            }
            Listen::Tcp(a) => Ok(Listener::Tcp(TcpListener::bind(a)?)),
        }
    }

    pub(crate) fn accept(&self) -> io::Result<Stream> {
        match self {
            Listener::Unix(l) => l.accept().map(|(s, _)| Stream::Unix(s)),
            Listener::Tcp(l) => l.accept().map(|(s, _)| Stream::Tcp(s)),
        }
    }
}

pub(crate) enum Stream {
    Unix(UnixStream),
    Tcp(TcpStream),
}

impl Stream {
    pub(crate) fn try_clone(&self) -> io::Result<Stream> {
        match self {
            Stream::Unix(s) => s.try_clone().map(Stream::Unix),
            Stream::Tcp(s) => s.try_clone().map(Stream::Tcp),
        }
    }

    pub(crate) fn set_read_timeout(&self, d: Option<Duration>) -> io::Result<()> {
        match self {
            Stream::Unix(s) => s.set_read_timeout(d),
            Stream::Tcp(s) => s.set_read_timeout(d),
        }
    }

    pub(crate) fn set_write_timeout(&self, d: Option<Duration>) -> io::Result<()> {
        match self {
            Stream::Unix(s) => s.set_write_timeout(d),
            Stream::Tcp(s) => s.set_write_timeout(d),
        }
    }

    pub(crate) fn shutdown(&self) {
        let _ = match self {
            Stream::Unix(s) => s.shutdown(std::net::Shutdown::Both),
            Stream::Tcp(s) => s.shutdown(std::net::Shutdown::Both),
        };
    }
}

impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        match self {
            Stream::Unix(s) => s.read(b),
            Stream::Tcp(s) => s.read(b),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Stream::Unix(s) => s.write(b),
            Stream::Tcp(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        match self {
            Stream::Unix(s) => s.flush(),
            Stream::Tcp(s) => s.flush(),
        }
    }
}

/// The unix socket path a `Listen` names, for `tailscale serve`.
pub(crate) fn socket_path(l: &Listen) -> Option<&Path> {
    match l {
        Listen::Unix(p) => Some(p),
        Listen::Tcp(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_may_be_listened_on() {
        assert!(Listen::parse("tcp:127.0.0.1:8787").is_ok());
        assert!(Listen::parse("tcp:[::1]:8787").is_ok());
        assert!(Listen::parse("unix:/run/user/1000/eclipse/x.sock").is_ok());
        for bad in [
            "tcp:0.0.0.0:8787",
            "tcp:192.168.1.5:8787",
            "tcp:100.89.221.80:8787",
            "tcp:[::]:8787",
            "8787",
            "http://127.0.0.1:1",
        ] {
            assert!(Listen::parse(bad).is_err(), "{bad}");
        }
    }
}
