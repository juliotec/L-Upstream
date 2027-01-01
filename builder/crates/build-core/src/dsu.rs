//! A DSU (cemuhook) client: the motion a server on this PC or its network sends, for the game's pads ([`crate::pads`],
//! the Motion page's Gyro server).
//!
//! The protocol is DS4Windows' UDP one: the client asks for every pad's data ([`request`]), the server streams it to the
//! asking port while asked again now and then. Only that one request is sent, only to a loopback, private or link-local
//! IPv4 address ([`server_address`]: the string comes from the game, which may be confined with no network of its own),
//! and only six finite numbers of a reply go on. Buttons, sticks and touch are ignored.

use std::net::{Ipv4Addr, SocketAddrV4, UdpSocket};

#[cfg(test)]
mod tests;

/// Where Auto looks, and the port of an address given without one.
const PORT: u16 = 26760;
/// A pad data packet.
const DATA_BYTES: usize = 100;
const PAD_DATA: u32 = 0x10_0002;
const PROTOCOL: u16 = 1001;
/// The server drops a client that has not asked for a few seconds.
const ASK_MS: u64 = 1000;
/// How long a sample stands for the motion.
const STALE_MS: u64 = 500;
const G: f32 = 9.806_65;

/// The server a setting names: `auto` (this PC's, port 26760), an IPv4 address, or `address:port`. `None` for an empty
/// one, a name, and any address beyond this PC and its own network.
#[must_use]
pub fn server_address(setting: &str) -> Option<SocketAddrV4> {
    let s = setting.trim();
    if s.eq_ignore_ascii_case("auto") {
        return Some(SocketAddrV4::new(Ipv4Addr::LOCALHOST, PORT));
    }
    let at = s.parse::<SocketAddrV4>().ok().or_else(|| Some(SocketAddrV4::new(s.parse().ok()?, PORT)))?;
    let ip = at.ip();
    (at.port() != 0 && (ip.is_loopback() || ip.is_private() || ip.is_link_local())).then_some(at)
}

/// CRC-32 (IEEE), which the protocol checks each packet by.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes
        .iter()
        .fold(!0u32, |c, &b| (0..8).fold(c ^ u32::from(b), |c, _| (c >> 1) ^ (0xedb8_8320 & (c & 1).wrapping_neg())))
}

/// Every pad's data asked for (flags 0).
fn request(client: u32) -> [u8; 28] {
    let mut p = [0; 28];
    p[..4].copy_from_slice(b"DSUC");
    p[4..6].copy_from_slice(&PROTOCOL.to_le_bytes());
    p[6..8].copy_from_slice(&12u16.to_le_bytes());
    p[12..16].copy_from_slice(&client.to_le_bytes());
    p[16..20].copy_from_slice(&PAD_DATA.to_le_bytes());
    let crc = crc32(&p);
    p[8..12].copy_from_slice(&crc.to_le_bytes());
    p
}

/// A pad's motion, in SDL's frame and units: m/s² and rad/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// The server's slot.
    pub slot: u8,
    /// Which server and slot, never 0 from [`Client::poll`]: the game's filter learns each one's bias apart.
    pub source: u32,
    /// The accelerometer.
    pub accel: [f32; 3],
    /// The gyroscope.
    pub gyro: [f32; 3],
}

/// A packet's motion: `None` for anything but a connected, active pad's data with its CRC right and finite numbers.
fn parse_data(packet: &[u8]) -> Option<Sample> {
    let mut p: [u8; DATA_BYTES] = packet.try_into().ok()?;
    let word = |p: &[u8], at: usize| u32::from_le_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]]);
    let crc = word(&p, 8);
    p[8..12].fill(0);
    if &p[..4] != b"DSUS"
        || u16::from_le_bytes([p[4], p[5]]) != PROTOCOL
        || usize::from(u16::from_le_bytes([p[6], p[7]])) != DATA_BYTES - 16
        || crc32(&p) != crc
        || word(&p, 16) != PAD_DATA
        || p[20] > 3
        || p[21] != 2
        || p[31] != 1
    {
        return None;
    }
    let v: [f32; 6] = std::array::from_fn(|i| f32::from_bits(word(&p, 76 + 4 * i)));
    // (the wire has g and degrees a second, DS4Windows' signs: the accelerometer's all turned round, the gyroscope's
    // yaw and roll)
    // (past any controller's range: a broken server, whose numbers would upset the game's filter)
    if v[..3].iter().any(|a| a.abs() > 64.0) || v[3..].iter().any(|g| g.abs() > 10_000.0) {
        return None;
    }
    let accel = [-v[0] * G, -v[1] * G, -v[2] * G];
    let gyro = [v[3], -v[4], -v[5]].map(f32::to_radians);
    accel.iter().chain(&gyro).all(|x| x.is_finite()).then_some(Sample { slot: p[20], source: 0, accel, gyro })
}

/// The connection to one server, polled with the pads: nothing of it blocks.
#[derive(Default)]
pub struct Client {
    server: Option<SocketAddrV4>,
    socket: Option<UdpSocket>,
    /// When the last request went out, to any server: the game names the server, and no naming sends faster.
    asked_ms: Option<u64>,
    /// When the last poll was.
    polled_ms: Option<u64>,
    /// The last sample and when it came.
    latest: Option<(Sample, u64)>,
    said: bool,
    /// The last setting refused, said once.
    refused: String,
}

impl Client {
    /// [`Client::poll`] for the server a setting names ([`server_address`]), saying once when it takes none of it.
    pub fn poll_setting(&mut self, setting: &str, now_ms: u64) -> Option<Sample> {
        let server = server_address(setting);
        if server.is_none() && !setting.is_empty() && self.refused != setting {
            tracing::warn!(
                target: crate::pads::TARGET,
                "pads: motion: {setting:?} is no DSU server address the builder takes (this PC's or its network's IPv4)"
            );
            setting.clone_into(&mut self.refused);
        }
        self.poll(server, now_ms)
    }

    /// The motion at `now_ms` from `server`: `None` without a server, or without data of it in the last half second.
    /// Another server, or none, forgets the last one's.
    pub fn poll(&mut self, server: Option<SocketAddrV4>, now_ms: u64) -> Option<Sample> {
        // (a game's start starts its clock again, and the client outlives the game)
        if self.asked_ms.is_some_and(|t| now_ms < t) {
            *self = Self::default();
        }
        if server != self.server {
            *self =
                Self { server, asked_ms: self.asked_ms, refused: std::mem::take(&mut self.refused), ..Self::default() };
        }
        let server = server?;
        if self.socket.is_none() {
            // (connected: only that server's datagrams come in)
            let any = if server.ip().is_loopback() { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
            self.socket = UdpSocket::bind((any, 0))
                .and_then(|s| s.connect(server).and_then(|()| s.set_nonblocking(true)).map(|()| s))
                .ok();
        }
        let socket = self.socket.as_ref()?;
        if self.asked_ms.is_none_or(|t| now_ms.saturating_sub(t) >= ASK_MS) {
            self.asked_ms = Some(now_ms);
            // (no server there: the send or the next receive fails, and it is asked again in a second)
            let _ = socket.send(&request(std::process::id()));
        }
        let mut packet = [0; DATA_BYTES + 1];
        // (a packet is dated when it is read: after a pause, what queued is old, and all of it is dropped)
        if self.polled_ms.replace(now_ms).is_some_and(|t| now_ms.saturating_sub(t) >= STALE_MS) {
            for _ in 0..4096 {
                if socket.recv(&mut packet).is_err_and(|e| e.kind() == std::io::ErrorKind::WouldBlock) {
                    break;
                }
            }
            self.latest = None;
            return None;
        }
        let mut latest = self.latest.filter(|&(_, t)| now_ms.saturating_sub(t) < STALE_MS);
        for _ in 0..64 {
            let Ok(n) = socket.recv(&mut packet) else { break };
            if let Some(s) = parse_data(&packet[..n])
                && latest.is_none_or(|(l, _)| l.slot == s.slot)
            {
                let ([a, b, c, d], [e, f]) = (server.ip().octets(), server.port().to_le_bytes());
                let source = crc32(&[a, b, c, d, e, f, s.slot]).max(1);
                latest = Some((Sample { source, ..s }, now_ms));
            }
        }
        self.latest = latest;
        if latest.is_some() && !std::mem::replace(&mut self.said, true) {
            tracing::info!(target: crate::pads::TARGET, "pads: motion: from the DSU server at {server}");
        }
        latest.map(|(s, _)| s)
    }
}
