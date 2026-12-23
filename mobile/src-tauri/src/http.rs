//! A tiny HTTP/1.1 client for the two calls pairing needs (`GET /info`,
//! `POST /pair`). Not a library on purpose: `POST /pair` waits up to two minutes
//! for a person to press Approve, and has to be cancellable (press Cancel in the
//! app and the computer's dialog must go away), which means owning the socket.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug)]
pub struct Resp {
    pub status: u16,
    pub body: String,
}

/// Lets another thread cut a request short.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Mutex<Option<TcpStream>>>);

impl Cancel {
    pub fn cancel(&self) {
        if let Some(s) = self.0.lock().unwrap().take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
    fn hold(&self, s: &TcpStream) {
        *self.0.lock().unwrap() = s.try_clone().ok();
    }
}

pub fn request(
    addr: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
    connect: Duration,
    read: Duration,
    cancel: Option<&Cancel>,
) -> Result<Resp, String> {
    let sa = addr
        .to_socket_addrs()
        .map_err(|e| format!("cannot resolve {addr}: {e}"))?
        .next()
        .ok_or_else(|| format!("cannot resolve {addr}"))?;
    let mut s = TcpStream::connect_timeout(&sa, connect).map_err(|e| format!("cannot reach {addr}: {e}"))?;
    s.set_read_timeout(Some(read)).ok();
    s.set_write_timeout(Some(Duration::from_secs(10))).ok();
    if let Some(c) = cancel {
        c.hold(&s);
    }
    let body = body.unwrap_or("");
    // One write: head and body in a single segment.
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    // Bounded: a hostile server cannot make us read forever.
    s.take(1 << 20).read_to_end(&mut raw).map_err(|e| {
        if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut { "timed out".to_string() } else { e.to_string() }
    })?;
    parse(&raw)
}

fn parse(raw: &[u8]) -> Result<Resp, String> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no response")?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let rest = &raw[split + 4..];
    let status: u16 = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse().ok()).ok_or("bad response")?;
    let chunked = head.lines().any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked"));
    let body = if chunked { dechunk(rest) } else { rest.to_vec() };
    Ok(Resp { status, body: String::from_utf8_lossy(&body).to_string() })
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let Some(i) = b.windows(2).position(|w| w == b"\r\n") else { break };
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[..i]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        b = &b[i + 2..];
        if size == 0 || b.len() < size {
            break;
        }
        out.extend_from_slice(&b[..size]);
        b = b.get(size + 2..).unwrap_or(&[]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn serve_once(reply: &'static str, delay_ms: u64) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut buf = [0u8; 2048];
            let _ = c.read(&mut buf);
            let _ = c.set_read_timeout(Some(Duration::from_millis(50)));
            while matches!(c.read(&mut buf), Ok(n) if n > 0) {}
            std::thread::sleep(Duration::from_millis(delay_ms));
            let _ = c.write_all(reply.as_bytes());
        });
        addr
    }

    #[test]
    fn reads_status_and_body() {
        let a = serve_once("HTTP/1.1 403 Forbidden\r\ncontent-length: 29\r\n\r\n{\"error\":\"invalid_or_expired\"}", 0);
        let r = request(&a, "POST", "/pair", Some("{}"), Duration::from_secs(2), Duration::from_secs(2), None).unwrap();
        assert_eq!(r.status, 403);
        assert!(r.body.contains("invalid_or_expired"));
    }

    #[test]
    fn reads_a_chunked_body() {
        let a = serve_once("HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n", 0);
        let r = request(&a, "GET", "/info", None, Duration::from_secs(2), Duration::from_secs(2), None).unwrap();
        assert_eq!((r.status, r.body.as_str()), (200, "hello world"));
    }

    #[test]
    fn a_silent_server_times_out() {
        let a = serve_once("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n", 1500);
        let r = request(&a, "GET", "/info", None, Duration::from_secs(1), Duration::from_millis(200), None);
        assert_eq!(r.unwrap_err(), "timed out");
    }

    #[test]
    fn cancel_ends_a_waiting_request_at_once() {
        let a = serve_once("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n", 5000);
        let c = Cancel::default();
        let c2 = c.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            c2.cancel();
        });
        let t = std::time::Instant::now();
        let r = request(&a, "GET", "/pair", None, Duration::from_secs(1), Duration::from_secs(30), Some(&c));
        assert!(r.is_err() && t.elapsed() < Duration::from_secs(3), "{r:?} after {:?}", t.elapsed());
    }

    #[test]
    fn an_unreachable_address_fails_fast() {
        let r = request("127.0.0.1:1", "GET", "/info", None, Duration::from_millis(300), Duration::from_secs(1), None);
        assert!(r.unwrap_err().contains("cannot reach"));
    }
}
