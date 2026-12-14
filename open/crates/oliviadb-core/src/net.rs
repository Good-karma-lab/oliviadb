// SPDX-License-Identifier: Apache-2.0
//! Outgoing TCP connections for the command-line tools and HTTP runners: a name can resolve to
//! several addresses (`localhost` is `::1` and `127.0.0.1`, and the server may listen on only
//! one of them), so every address is tried in the order the resolver gives, and the error names
//! the last one that failed.

use std::io;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Connect to the first of `addrs` that accepts, within `timeout` for each.
pub fn connect_first(addrs: &[SocketAddr], timeout: Duration) -> io::Result<TcpStream> {
    let mut last = None;
    for a in addrs {
        match TcpStream::connect_timeout(a, timeout) {
            Ok(s) => return Ok(s),
            Err(e) => last = Some(io::Error::new(e.kind(), format!("{a}: {e}"))),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no address")))
}

/// Resolve `host:port` and connect to the first address that accepts.
pub fn connect_any(host: &str, port: u16, timeout: Duration) -> io::Result<TcpStream> {
    let addrs: Vec<SocketAddr> = (host, port).to_socket_addrs()?.collect();
    connect_first(&addrs, timeout).map_err(|e| io::Error::new(e.kind(), format!("{host}:{port}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn a_refused_first_address_falls_through_to_the_next() {
        // A port nobody listens on, on the IPv6 loopback (where `localhost` resolves first on
        // many hosts), then the listener on the IPv4 loopback.
        let closed = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addrs = [SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], closed)), SocketAddr::from(([127, 0, 0, 1], closed)), listener.local_addr().unwrap()];
        let s = connect_first(&addrs, Duration::from_secs(2)).unwrap();
        assert_eq!(s.peer_addr().unwrap(), listener.local_addr().unwrap());
    }

    #[test]
    fn no_address_answering_is_an_error_naming_the_last() {
        let closed = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let e = connect_first(&[SocketAddr::from(([127, 0, 0, 1], closed))], Duration::from_secs(2)).unwrap_err();
        assert!(e.to_string().contains(&closed.to_string()), "{e}");
        assert!(connect_first(&[], Duration::from_secs(1)).is_err());
    }
}
