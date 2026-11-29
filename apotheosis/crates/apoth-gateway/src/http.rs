// SPDX-License-Identifier: AGPL-3.0-only
//! The smallest HTTP/1.1 the gateway needs (ADR 0133): one request per connection, a
//! bounded header block, a bounded body, no keep-alive, no chunked bodies, no TLS.
//! `tailscale serve` terminates HTTPS in front of this, and the listener is a `0600` unix
//! socket (or loopback in development), so the parser only has to be strict, not complete.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

pub(crate) const MAX_HEAD: usize = 16 * 1024;
pub(crate) const MAX_BODY: usize = 4 * 1024;
/// The whole request must arrive within this (a slow-loris bound).
pub(crate) const READ_WITHIN: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub(crate) struct Request {
    pub(crate) method: String,
    /// Path without the query.
    pub(crate) path: String,
    pub(crate) query: HashMap<String, String>,
    /// Lower-cased names.
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: Vec<u8>,
}

impl Request {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    /// The value of cookie `name`.
    pub(crate) fn cookie(&self, name: &str) -> Option<&str> {
        self.header("cookie")?.split(';').find_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            (k == name).then_some(v)
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ParseError {
    Incomplete,
    Bad(&'static str),
    TooLarge,
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                let h = std::str::from_utf8(&b[i + 1..i + 3])
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                if let Some(v) = h {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parse the head (up to and excluding the blank line). Returns the request with an empty
/// body and the declared body length.
pub(crate) fn parse_head(head: &[u8]) -> Result<(Request, usize), ParseError> {
    let text = std::str::from_utf8(head).map_err(|_| ParseError::Bad("non-UTF-8 head"))?;
    let mut lines = text.split("\r\n");
    let first = lines.next().ok_or(ParseError::Bad("empty request"))?;
    let mut it = first.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (it.next(), it.next(), it.next(), it.next())
    else {
        return Err(ParseError::Bad("bad request line"));
    };
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(ParseError::Bad("bad version"));
    }
    if !matches!(method, "GET" | "POST") {
        return Err(ParseError::Bad("method not allowed"));
    }
    if !target.starts_with('/') || target.starts_with("//") {
        return Err(ParseError::Bad("bad target"));
    }
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    // Judged after decoding, so %2e%2e and %00 cannot smuggle what the raw check refuses.
    let path = percent_decode(path);
    if path.contains("..") || path.contains('\0') || path.contains('\\') {
        return Err(ParseError::Bad("bad path"));
    }
    let query = q
        .split('&')
        .filter(|kv| !kv.is_empty())
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect();
    let mut headers = HashMap::new();
    for l in lines {
        if l.is_empty() {
            continue;
        }
        let (k, v) = l.split_once(':').ok_or(ParseError::Bad("bad header"))?;
        if k.is_empty() || k.contains(' ') {
            return Err(ParseError::Bad("bad header name"));
        }
        let k = k.to_ascii_lowercase();
        // A repeated header is ambiguous; refuse rather than pick one.
        if headers.insert(k, v.trim().to_owned()).is_some() {
            return Err(ParseError::Bad("repeated header"));
        }
    }
    if headers.contains_key("transfer-encoding") {
        return Err(ParseError::Bad("chunked bodies are not accepted"));
    }
    let len = match headers.get("content-length") {
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| ParseError::Bad("bad content-length"))?,
        None => 0,
    };
    if len > MAX_BODY {
        return Err(ParseError::TooLarge);
    }
    Ok((
        Request {
            method: method.to_owned(),
            path,
            query,
            headers,
            body: Vec::new(),
        },
        len,
    ))
}

/// Read one request from `s`, with the deadline of [`READ_WITHIN`].
pub(crate) fn read_request<S: Read>(
    s: &mut S,
    set_timeout: impl Fn(Duration),
) -> Result<Request, ParseError> {
    let t0 = Instant::now();
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 2048];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return Err(ParseError::TooLarge);
        }
        let left = READ_WITHIN.saturating_sub(t0.elapsed());
        if left.is_zero() {
            return Err(ParseError::Incomplete);
        }
        set_timeout(left);
        match s.read(&mut chunk) {
            Ok(0) => return Err(ParseError::Incomplete),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(ParseError::Incomplete),
        }
    };
    let (mut req, len) = parse_head(&buf[..head_end])?;
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let left = READ_WITHIN.saturating_sub(t0.elapsed());
        if left.is_zero() {
            return Err(ParseError::Incomplete);
        }
        set_timeout(left);
        match s.read(&mut chunk) {
            Ok(0) => return Err(ParseError::Incomplete),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(ParseError::Incomplete),
        }
    }
    body.truncate(len);
    req.body = body;
    Ok(req)
}

/// The headers every response carries. The page and its wasm come from this origin only;
/// nothing is cached, and nothing may frame it.
const COMMON: &str = "Cache-Control: no-store\r\n\
X-Content-Type-Options: nosniff\r\n\
Referrer-Policy: no-referrer\r\n\
Cross-Origin-Opener-Policy: same-origin\r\n\
Cross-Origin-Resource-Policy: same-origin\r\n\
Content-Security-Policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; \
connect-src 'self'; img-src 'self' data:; manifest-src 'self'; base-uri 'none'; form-action 'none'; \
frame-ancestors 'none'\r\n\
Connection: close\r\n";

pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) content_type: &'static str,
    pub(crate) body: Vec<u8>,
    pub(crate) set_cookie: Option<String>,
    pub(crate) extra: Vec<(&'static str, String)>,
}

impl Response {
    pub(crate) fn new(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Self {
        Response {
            status,
            content_type,
            body: body.into(),
            set_cookie: None,
            extra: Vec::new(),
        }
    }

    pub(crate) fn json(status: u16, v: &serde_json::Value) -> Self {
        Self::new(status, "application/json", v.to_string())
    }

    pub(crate) fn text(status: u16, s: &str) -> Self {
        Self::new(status, "text/plain; charset=utf-8", s)
    }

    fn reason(&self) -> &'static str {
        match self.status {
            200 => "OK",
            101 => "Switching Protocols",
            204 => "No Content",
            400 => "Bad Request",
            401 => "Unauthorized",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            413 => "Content Too Large",
            429 => "Too Many Requests",
            503 => "Service Unavailable",
            _ => "Error",
        }
    }

    pub(crate) fn write<W: Write>(&self, w: &mut W) -> io::Result<()> {
        let mut head = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n{COMMON}",
            self.status,
            self.reason(),
            self.content_type,
            self.body.len()
        );
        if let Some(c) = &self.set_cookie {
            head.push_str(&format!("Set-Cookie: {c}\r\n"));
        }
        for (k, v) in &self.extra {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("\r\n");
        w.write_all(head.as_bytes())?;
        w.write_all(&self.body)?;
        w.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Result<(Request, usize), ParseError> {
        parse_head(s.as_bytes())
    }

    #[test]
    fn a_plain_request_parses() {
        let (r, n) = parse(
            "POST /api/login?x=1&y=a%20b HTTP/1.1\r\nHost: m.ts.net\r\nContent-Length: 12\r\nCookie: a=b; ec_rs=tok",
        )
        .unwrap();
        assert_eq!(
            (r.method.as_str(), r.path.as_str(), n),
            ("POST", "/api/login", 12)
        );
        assert_eq!(r.query["y"], "a b");
        assert_eq!(r.header("host"), Some("m.ts.net"));
        assert_eq!(r.cookie("ec_rs"), Some("tok"));
        assert_eq!(r.cookie("nope"), None);
    }

    #[test]
    fn hostile_requests_are_refused() {
        for bad in [
            "GET / HTTP/2\r\nHost: x",
            "PUT / HTTP/1.1\r\nHost: x",
            "GET //evil HTTP/1.1\r\nHost: x",
            "GET /../etc/passwd HTTP/1.1\r\nHost: x",
            "GET /a%2e%2e/b HTTP/1.1\r\nHost: x",
            "GET / HTTP/1.1\r\nHost: x\r\nHost: y",
            "GET / HTTP/1.1\r\nTransfer-Encoding: chunked",
            "GET / HTTP/1.1\r\nContent-Length: abc",
            "GET / HTTP/1.1\r\nbad header",
            "GET /\x00 HTTP/1.1\r\nHost: x",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            parse("POST / HTTP/1.1\r\nContent-Length: 99999").unwrap_err(),
            ParseError::TooLarge
        );
    }

    #[test]
    fn a_body_that_trickles_in_is_assembled() {
        struct Dribble(Vec<Vec<u8>>);
        impl Read for Dribble {
            fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
                if self.0.is_empty() {
                    return Ok(0);
                }
                let c = self.0.remove(0);
                b[..c.len()].copy_from_slice(&c);
                Ok(c.len())
            }
        }
        let mut d = Dribble(vec![
            b"POST /x HTTP/1.1\r\nContent-Le".to_vec(),
            b"ngth: 5\r\n\r\nhel".to_vec(),
            b"lo and more".to_vec(),
        ]);
        let r = read_request(&mut d, |_| {}).unwrap();
        assert_eq!(r.body, b"hello");
    }

    #[test]
    fn responses_carry_the_security_headers_and_no_cache() {
        let mut out = Vec::new();
        Response::text(200, "hi").write(&mut out).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.starts_with("HTTP/1.1 200 OK\r\n"));
        for h in [
            "Cache-Control: no-store",
            "X-Content-Type-Options: nosniff",
            "frame-ancestors 'none'",
            "script-src 'self' 'wasm-unsafe-eval'",
        ] {
            assert!(s.contains(h), "{h}");
        }
        assert!(s.ends_with("\r\n\r\nhi"));
    }
}
