//! Minimal blocking miIO client (UDP 54321), wire-compatible with python-miio.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use aes::cipher::{BlockDecryptMut, BlockEncryptMut as _, KeyIvInit, block_padding::Pkcs7};
use md5::{Digest, Md5};
use serde_json::{Value, json};

type Enc = cbc::Encryptor<aes::Aes128>;
type Dec = cbc::Decryptor<aes::Aes128>;

pub const PORT: u16 = 54321;
const HELLO: [u8; 32] = {
    let mut p = [0xffu8; 32];
    p[0] = 0x21;
    p[1] = 0x31;
    p[2] = 0x00;
    p[3] = 0x20;
    p
};

#[derive(Debug)]
pub enum MiioError {
    Io(io::Error),
    Protocol(String),
    Device(String),
}

impl std::fmt::Display for MiioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MiioError::Io(e) if e.kind() == io::ErrorKind::WouldBlock
                || e.kind() == io::ErrorKind::TimedOut =>
            {
                write!(f, "bulb did not respond")
            }
            MiioError::Io(e) => write!(f, "network error: {e}"),
            MiioError::Protocol(m) => write!(f, "protocol error: {m}"),
            MiioError::Device(m) => write!(f, "bulb error: {m}"),
        }
    }
}

impl From<io::Error> for MiioError {
    fn from(e: io::Error) -> Self {
        MiioError::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, MiioError>;

pub fn parse_token(hex: &str) -> Option<[u8; 16]> {
    let hex = hex.trim();
    if hex.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, chunk) in hex.as_bytes().chunks(2).enumerate() {
        let s = std::str::from_utf8(chunk).ok()?;
        out[i] = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

fn md5(parts: &[&[u8]]) -> [u8; 16] {
    let mut h = Md5::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

pub struct MiioClient {
    sock: UdpSocket,
    token: [u8; 16],
    key: [u8; 16],
    iv: [u8; 16],
    device_id: Option<[u8; 4]>,
    stamp: u32,
    stamp_at: Instant,
    next_id: u32,
}

impl MiioClient {
    pub fn new(ip: Ipv4Addr, token: [u8; 16]) -> Result<Self> {
        let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        sock.connect(SocketAddr::from((ip, PORT)))?;
        sock.set_read_timeout(Some(Duration::from_millis(1500)))?;
        let key = md5(&[&token]);
        let iv = md5(&[&key, &token]);
        Ok(Self {
            sock,
            token,
            key,
            iv,
            device_id: None,
            stamp: 0,
            stamp_at: Instant::now(),
            // Device rejects repeated ids for a while; start somewhere random-ish.
            next_id: (std::process::id() % 5000) + 1,
        })
    }

    fn handshake(&mut self) -> Result<()> {
        self.sock.send(&HELLO)?;
        let mut buf = [0u8; 64];
        let n = self.sock.recv(&mut buf)?;
        if n < 32 || buf[0] != 0x21 || buf[1] != 0x31 {
            return Err(MiioError::Protocol(format!("bad hello reply ({n} bytes)")));
        }
        self.device_id = Some(buf[8..12].try_into().unwrap());
        self.stamp = u32::from_be_bytes(buf[12..16].try_into().unwrap());
        self.stamp_at = Instant::now();
        Ok(())
    }

    pub fn device_id(&self) -> Option<u32> {
        self.device_id.map(u32::from_be_bytes)
    }

    /// Sends one request, retrying with a fresh handshake on failure.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let mut last = None;
        for attempt in 0..3 {
            if attempt > 0 || self.device_id.is_none() {
                if let Err(e) = self.handshake() {
                    last = Some(e);
                    continue;
                }
            }
            match self.exchange(method, &params) {
                Ok(v) => return Ok(v),
                Err(e @ MiioError::Device(_)) => return Err(e),
                Err(e) => {
                    self.next_id = self.next_id.wrapping_add(100);
                    last = Some(e);
                }
            }
        }
        Err(last.unwrap_or_else(|| MiioError::Protocol("no response".into())))
    }

    fn exchange(&mut self, method: &str, params: &Value) -> Result<Value> {
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        let req = json!({ "id": id, "method": method, "params": params });
        let mut plain = serde_json::to_vec(&req).expect("json");
        plain.push(0);
        let encrypted =
            Enc::new(&self.key.into(), &self.iv.into()).encrypt_padded_vec_mut::<Pkcs7>(&plain);

        let stamp = self.stamp + self.stamp_at.elapsed().as_secs() as u32 + 1;
        let len = (32 + encrypted.len()) as u16;
        let mut packet = Vec::with_capacity(len as usize);
        packet.extend_from_slice(&[0x21, 0x31]);
        packet.extend_from_slice(&len.to_be_bytes());
        packet.extend_from_slice(&[0, 0, 0, 0]);
        packet.extend_from_slice(&self.device_id.unwrap());
        packet.extend_from_slice(&stamp.to_be_bytes());
        let checksum = md5(&[&packet, &self.token, &encrypted]);
        packet.extend_from_slice(&checksum);
        packet.extend_from_slice(&encrypted);
        self.sock.send(&packet)?;

        let mut buf = [0u8; 4096];
        let deadline = Instant::now() + Duration::from_millis(1500);
        loop {
            let n = self.sock.recv(&mut buf)?;
            if n < 32 {
                continue;
            }
            self.stamp = u32::from_be_bytes(buf[12..16].try_into().unwrap());
            self.stamp_at = Instant::now();
            if n == 32 {
                return Ok(Value::Null);
            }
            let mut body = buf[32..n].to_vec();
            let plain = Dec::new(&self.key.into(), &self.iv.into())
                .decrypt_padded_mut::<Pkcs7>(&mut body)
                .map_err(|_| MiioError::Protocol("decrypt failed (wrong token?)".into()))?;
            let end = plain.iter().position(|&b| b == 0).unwrap_or(plain.len());
            let resp: Value = serde_json::from_slice(&plain[..end])
                .map_err(|e| MiioError::Protocol(e.to_string()))?;
            // Ignore stale replies to earlier (retried) requests.
            if resp.get("id").and_then(Value::as_u64) != Some(id as u64) {
                if Instant::now() > deadline {
                    return Err(MiioError::Protocol("reply id mismatch".into()));
                }
                continue;
            }
            if let Some(err) = resp.get("error") {
                return Err(MiioError::Device(err.to_string()));
            }
            return Ok(resp.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

/// Broadcasts a hello on the LAN and returns the first miIO device that answers.
pub fn discover(timeout: Duration) -> io::Result<Option<Ipv4Addr>> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    sock.set_broadcast(true)?;
    sock.set_read_timeout(Some(Duration::from_millis(400)))?;
    let deadline = Instant::now() + timeout;
    let mut buf = [0u8; 64];
    while Instant::now() < deadline {
        sock.send_to(&HELLO, (Ipv4Addr::BROADCAST, PORT))?;
        if let Ok((n, SocketAddr::V4(addr))) = sock.recv_from(&mut buf) {
            if n >= 32 && buf[0] == 0x21 && buf[1] == 0x31 {
                return Ok(Some(*addr.ip()));
            }
        }
    }
    Ok(None)
}
