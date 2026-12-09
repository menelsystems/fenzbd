//! `fenzbd healthcheck [HOST:PORT]`: a tiny HTTP probe for container `HEALTHCHECK`s.
//!
//! The scratch image has no `curl`, so the binary checks itself. It sends
//! `GET /api?mode=version` (answered without an API key) and succeeds on a `200` status.
//! The address defaults to `127.0.0.1:8080` and can be overridden by the argument or the
//! `FENZBD_HEALTHCHECK_ADDR` environment variable.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

/// Address probed when none is given.
pub const DEFAULT_ADDR: &str = "127.0.0.1:8080";
const TIMEOUT: Duration = Duration::from_secs(3);

/// Probes `addr` and returns `Ok(())` when the server answers `/api?mode=version` with 200.
///
/// # Errors
/// A message describing why the probe failed (connect, I/O, or a non-200 status).
pub fn probe(addr: &str) -> Result<(), String> {
    let target = addr
        .to_socket_addrs()
        .map_err(|e| format!("bad address {addr}: {e}"))?
        .next()
        .ok_or_else(|| format!("no address for {addr}"))?;
    let mut stream =
        TcpStream::connect_timeout(&target, TIMEOUT).map_err(|e| format!("connect {addr}: {e}"))?;
    stream
        .set_read_timeout(Some(TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(TIMEOUT)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(
            b"GET /api?mode=version HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .map_err(|e| format!("write: {e}"))?;
    let mut head = [0u8; 32];
    let mut got = 0;
    while got < head.len() {
        match stream.read(&mut head[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) => return Err(format!("read: {e}")),
        }
    }
    let line = String::from_utf8_lossy(&head[..got]);
    let mut parts = line.split_whitespace();
    match (parts.next(), parts.next()) {
        (Some(v), Some("200")) if v.starts_with("HTTP/1.") => Ok(()),
        _ => Err(format!("unexpected response: {:?}", line.trim())),
    }
}

/// Entry point for the subcommand; `arg` is the optional address argument.
///
/// # Errors
/// See [`probe`].
pub fn run(arg: Option<String>) -> Result<(), String> {
    let addr = arg
        .or_else(|| std::env::var("FENZBD_HEALTHCHECK_ADDR").ok())
        .unwrap_or_else(|| DEFAULT_ADDR.to_owned());
    probe(&addr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn serve(status: &'static str) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 256];
                let _ = s.read(&mut buf);
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n");
            }
        });
        addr
    }

    #[test]
    fn ok_on_200() {
        assert!(probe(&serve("200 OK")).is_ok());
    }

    #[test]
    fn err_on_503() {
        assert!(probe(&serve("503 Service Unavailable")).is_err());
    }

    #[test]
    fn err_when_nothing_listens() {
        let addr = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().to_string()
        };
        assert!(probe(&addr).is_err());
    }
}
