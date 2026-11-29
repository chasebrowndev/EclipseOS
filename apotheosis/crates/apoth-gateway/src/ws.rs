// SPDX-License-Identifier: AGPL-3.0-only
//! WebSocket (RFC 6455) as the gateway needs it: the server side only, binary messages,
//! no extensions, no fragmentation. A client frame must be masked; anything else, an
//! oversize frame or a fragmented message closes the connection.

use std::io::{self, Read, Write};

use base64::Engine as _;
use sha1::{Digest, Sha1};

/// Largest client message (input and resize records, never pages).
pub(crate) const MAX_MESSAGE: usize = 1 << 20;

pub(crate) const OP_CONT: u8 = 0x0;
pub(crate) const OP_TEXT: u8 = 0x1;
pub(crate) const OP_BINARY: u8 = 0x2;
pub(crate) const OP_CLOSE: u8 = 0x8;
pub(crate) const OP_PING: u8 = 0x9;
pub(crate) const OP_PONG: u8 = 0xA;

/// `Sec-WebSocket-Accept` for a client key (RFC 6455 §4.2.2).
pub(crate) fn accept_key(client_key: &str) -> String {
    let mut h = Sha1::new();
    h.update(client_key.trim().as_bytes());
    h.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64::engine::general_purpose::STANDARD.encode(h.finalize())
}

/// The 101 response head.
pub(crate) fn upgrade_response(client_key: &str) -> String {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {}\r\nCache-Control: no-store\r\n\r\n",
        accept_key(client_key)
    )
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Frame {
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong,
    Close,
}

fn protocol(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// Read one client frame. `Ok(None)` is a clean end of stream.
pub(crate) fn read_frame<R: Read>(r: &mut R) -> io::Result<Option<Frame>> {
    let mut h = [0u8; 2];
    match r.read_exact(&mut h) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let fin = h[0] & 0x80 != 0;
    if h[0] & 0x70 != 0 {
        return Err(protocol("reserved bits set"));
    }
    let op = h[0] & 0x0f;
    if h[1] & 0x80 == 0 {
        return Err(protocol("client frame not masked"));
    }
    let mut len = u64::from(h[1] & 0x7f);
    if len == 126 {
        let mut b = [0u8; 2];
        r.read_exact(&mut b)?;
        len = u64::from(u16::from_be_bytes(b));
    } else if len == 127 {
        let mut b = [0u8; 8];
        r.read_exact(&mut b)?;
        len = u64::from_be_bytes(b);
    }
    let is_control = op & 0x8 != 0;
    if is_control && (!fin || len > 125) {
        return Err(protocol("bad control frame"));
    }
    if !is_control && !fin {
        return Err(protocol("fragmented messages are not accepted"));
    }
    if len > MAX_MESSAGE as u64 {
        return Err(protocol("message too large"));
    }
    let mut mask = [0u8; 4];
    r.read_exact(&mut mask)?;
    let mut p = vec![0u8; len as usize];
    r.read_exact(&mut p)?;
    for (i, b) in p.iter_mut().enumerate() {
        *b ^= mask[i & 3];
    }
    match op {
        OP_BINARY => Ok(Some(Frame::Binary(p))),
        OP_PING => Ok(Some(Frame::Ping(p))),
        OP_PONG => Ok(Some(Frame::Pong)),
        OP_CLOSE => Ok(Some(Frame::Close)),
        OP_CONT => Err(protocol("unexpected continuation")),
        OP_TEXT => Err(protocol("text frames are not accepted")),
        _ => Err(protocol("unknown opcode")),
    }
}

/// Write one unmasked server frame.
pub(crate) fn write_frame<W: Write>(w: &mut W, op: u8, payload: &[u8]) -> io::Result<()> {
    let mut head = Vec::with_capacity(10);
    head.push(0x80 | op);
    match payload.len() {
        n if n < 126 => head.push(n as u8),
        n if n <= 0xffff => {
            head.push(126);
            head.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            head.push(127);
            head.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    w.write_all(&head)?;
    w.write_all(payload)?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn masked(op: u8, fin: bool, payload: &[u8]) -> Vec<u8> {
        let mask = [0x12, 0x34, 0x56, 0x78];
        let mut v = vec![if fin { 0x80 } else { 0 } | op];
        match payload.len() {
            n if n < 126 => v.push(0x80 | n as u8),
            n if n <= 0xffff => {
                v.push(0x80 | 126);
                v.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                v.push(0x80 | 127);
                v.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        v.extend_from_slice(&mask);
        v.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i & 3]));
        v
    }

    #[test]
    fn the_accept_key_matches_the_rfc_example() {
        // RFC 6455 §1.3.
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn frames_of_every_length_class_roundtrip() {
        for n in [0usize, 5, 125, 126, 70_000] {
            let p: Vec<u8> = (0..n).map(|i| i as u8).collect();
            let got = read_frame(&mut masked(OP_BINARY, true, &p).as_slice()).unwrap();
            assert_eq!(got, Some(Frame::Binary(p.clone())), "{n}");
            let mut out = Vec::new();
            write_frame(&mut out, OP_BINARY, &p).unwrap();
            assert_eq!(out[0], 0x82);
            assert!(out.ends_with(&p));
        }
    }

    #[test]
    fn control_frames() {
        assert_eq!(
            read_frame(&mut masked(OP_PING, true, b"hi").as_slice()).unwrap(),
            Some(Frame::Ping(b"hi".to_vec()))
        );
        assert_eq!(
            read_frame(&mut masked(OP_CLOSE, true, b"").as_slice()).unwrap(),
            Some(Frame::Close)
        );
        assert_eq!(read_frame(&mut [].as_slice()).unwrap(), None);
    }

    #[test]
    fn rule_breakers_are_refused() {
        // Unmasked.
        assert!(read_frame(&mut [0x82, 0x01, 0x00].as_slice()).is_err());
        // Fragmented, text, continuation, reserved bits, oversize, bad control.
        assert!(read_frame(&mut masked(OP_BINARY, false, b"x").as_slice()).is_err());
        assert!(read_frame(&mut masked(OP_TEXT, true, b"x").as_slice()).is_err());
        assert!(read_frame(&mut masked(OP_CONT, true, b"x").as_slice()).is_err());
        let mut rsv = masked(OP_BINARY, true, b"x");
        rsv[0] |= 0x40;
        assert!(read_frame(&mut rsv.as_slice()).is_err());
        let mut huge = vec![0x82, 0x80 | 127];
        huge.extend_from_slice(&((MAX_MESSAGE as u64) + 1).to_be_bytes());
        huge.extend_from_slice(&[0; 4]);
        assert!(read_frame(&mut huge.as_slice()).is_err());
        assert!(read_frame(&mut masked(OP_PING, true, &[0; 126]).as_slice()).is_err());
    }
}
