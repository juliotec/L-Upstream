use std::net::{Ipv4Addr, SocketAddrV4};

use super::*;

/// A pad data packet as a DSU server sends it, its CRC right.
pub(super) fn packet(slot: u8, accel: [f32; 3], gyro: [f32; 3]) -> [u8; DATA_BYTES] {
    let mut p = [0; DATA_BYTES];
    p[..4].copy_from_slice(b"DSUS");
    p[4..6].copy_from_slice(&1001u16.to_le_bytes());
    p[6..8].copy_from_slice(&84u16.to_le_bytes());
    p[16..20].copy_from_slice(&0x10_0002u32.to_le_bytes());
    (p[20], p[21], p[22], p[31]) = (slot, 2, 2, 1);
    for (i, v) in accel.into_iter().chain(gyro).enumerate() {
        p[76 + 4 * i..80 + 4 * i].copy_from_slice(&v.to_le_bytes());
    }
    seal(&mut p);
    p
}

fn seal(p: &mut [u8]) {
    p[8..12].fill(0);
    let c = crc32(p);
    p[8..12].copy_from_slice(&c.to_le_bytes());
}

#[test]
fn crc32_is_ieee() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
}

#[test]
fn address_forms() {
    let at = |a, b, c, d, port| Some(SocketAddrV4::new(Ipv4Addr::new(a, b, c, d), port));
    assert_eq!(server_address("auto"), at(127, 0, 0, 1, 26760));
    assert_eq!(server_address(" Auto "), at(127, 0, 0, 1, 26760));
    assert_eq!(server_address("192.168.1.20"), at(192, 168, 1, 20, 26760));
    assert_eq!(server_address("10.0.0.2:5000"), at(10, 0, 0, 2, 5000));
    assert_eq!(server_address("169.254.3.4"), at(169, 254, 3, 4, 26760));
    assert_eq!(server_address(""), None);
}

#[test]
fn public_and_named_addresses_are_refused() {
    for bad in [
        "8.8.8.8",
        "1.2.3.4:26760",
        "localhost",
        "my.server:26760",
        "127.0.0.1:0",
        "::1",
        "127.0.0.1:x",
        "0.0.0.0",
        "224.0.0.1",
        "255.255.255.255",
    ] {
        assert_eq!(server_address(bad), None, "{bad}");
    }
}

#[test]
fn request_bytes() {
    let r = request(0x1122_3344);
    assert_eq!(&r[..8], b"DSUC\xe9\x03\x0c\x00");
    assert_eq!(&r[12..], &[0x44, 0x33, 0x22, 0x11, 2, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut zeroed = r;
    zeroed[8..12].fill(0);
    assert_eq!(&r[8..12], &crc32(&zeroed).to_le_bytes());
}

// (A DSU server sending DS4Windows' axes: accelerometer -x, -y, -z and gyroscope pitch, -yaw, -roll of the frame SDL has)
#[test]
fn each_axis_maps_as_sdl_wants() {
    let s = parse_data(&packet(1, [1.0, 2.0, 3.0], [10.0, 20.0, 30.0])).unwrap();
    assert_eq!(s.slot, 1);
    assert_eq!(s.accel, [-G, -2.0 * G, -3.0 * G]);
    let r = std::f32::consts::PI / 180.0;
    assert_eq!(s.gyro, [10.0 * r, -20.0 * r, -30.0 * r]);
}

#[test]
fn bad_packets_are_ignored() {
    let good = packet(0, [0.0, -1.0, 0.0], [0.0; 3]);
    assert!(parse_data(&good).is_some());
    assert!(parse_data(&good[..99]).is_none(), "short");
    assert!(parse_data(b"junk").is_none());
    let mut crc = good;
    crc[80] ^= 1;
    assert!(parse_data(&crc).is_none(), "wrong CRC");
    for (at, v, what) in [
        (0, b'X', "magic"),
        (4, 0, "version"),
        (16, 1, "type"),
        (21, 0, "not connected"),
        (31, 0, "not active"),
        (20, 4, "slot"),
    ] {
        let mut p = good;
        p[at] = v;
        seal(&mut p);
        assert!(parse_data(&p).is_none(), "{what}");
    }
    assert!(parse_data(&packet(0, [f32::NAN, 0.0, 0.0], [0.0; 3])).is_none(), "NaN");
    assert!(parse_data(&packet(0, [0.0; 3], [f32::INFINITY, 0.0, 0.0])).is_none(), "infinite");
}

// ---- the client, against a server on loopback

struct Server(std::net::UdpSocket);

impl Server {
    fn new() -> Self {
        let s = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
        Self(s)
    }
    fn address(&self) -> SocketAddrV4 {
        SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.0.local_addr().unwrap().port())
    }
    /// The next request's sender.
    fn asked(&self) -> std::net::SocketAddr {
        let mut b = [0; 64];
        let (n, from) = self.0.recv_from(&mut b).expect("a request");
        assert_eq!((n, &b[..4]), (28, &b"DSUC"[..]));
        from
    }
    fn silent(&self) -> bool {
        self.0.set_nonblocking(true).unwrap();
        let none = self.0.recv_from(&mut [0; 64]).is_err();
        self.0.set_nonblocking(false).unwrap();
        none
    }
    fn send(&self, to: std::net::SocketAddr, slot: u8, x: f32) {
        self.0.send_to(&packet(slot, [x, 0.0, 0.0], [0.0; 3]), to).unwrap();
    }
}

/// Polls at `now` until the sample's accelerometer x is `-x` g (loopback delivers at once, but not before `send` returns
/// on every system).
fn until(c: &mut Client, at: SocketAddrV4, now: u64, x: f32) -> bool {
    for _ in 0..200 {
        if c.poll(Some(at), now).is_some_and(|s| s.accel[0] == -x * G) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    false
}

#[test]
fn asks_then_reads_and_asks_again_each_second() {
    let (server, mut c) = (Server::new(), Client::default());
    assert_eq!(c.poll(Some(server.address()), 0), None);
    let peer = server.asked();
    server.send(peer, 0, 1.0);
    assert!(until(&mut c, server.address(), 10, 1.0));
    assert!(server.silent(), "not asked again within the second");
    c.poll(Some(server.address()), 1000);
    server.asked();
}

#[test]
fn goes_stale_after_500ms() {
    let (server, mut c) = (Server::new(), Client::default());
    c.poll(Some(server.address()), 0);
    server.send(server.asked(), 0, 1.0);
    assert!(until(&mut c, server.address(), 10, 1.0));
    assert!(c.poll(Some(server.address()), 509).is_some());
    assert_eq!(c.poll(Some(server.address()), 510), None);
}

#[test]
fn keeps_one_slot_while_it_is_fresh() {
    let (server, mut c) = (Server::new(), Client::default());
    c.poll(Some(server.address()), 0);
    let peer = server.asked();
    server.send(peer, 2, 1.0);
    assert!(until(&mut c, server.address(), 10, 1.0));
    server.send(peer, 2, 2.0);
    server.send(peer, 0, 5.0); // (the last to come: it must not win)
    assert!(until(&mut c, server.address(), 20, 2.0));
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(c.poll(Some(server.address()), 30).map(|s| s.slot), Some(2));
    assert!(c.poll(Some(server.address()), 400).is_some()); // (polls go on: a pause drops what queued)
    server.send(peer, 0, 5.0);
    assert!(until(&mut c, server.address(), 600, 5.0), "another slot once the first is stale");
}

#[test]
fn off_forgets_and_another_server_starts_afresh() {
    let (server, other, mut c) = (Server::new(), Server::new(), Client::default());
    c.poll(Some(server.address()), 0);
    server.send(server.asked(), 0, 1.0);
    assert!(until(&mut c, server.address(), 10, 1.0));
    assert_eq!(c.poll(Some(other.address()), 1000), None, "the old server's sample");
    other.asked();
    assert_eq!(c.poll(None, 1010), None);
    c.poll(Some(other.address()), 2000);
    other.asked();
}

// (the game names the server: however often it names another, a request goes out once a second at most)
#[test]
fn naming_other_servers_does_not_send_faster() {
    let (one, two, mut c) = (Server::new(), Server::new(), Client::default());
    c.poll(Some(one.address()), 0);
    one.asked();
    for now in (1..1000).step_by(100) {
        c.poll(Some(two.address()), now);
        c.poll(None, now + 1);
        c.poll(Some(one.address()), now + 2);
    }
    assert!(one.silent() && two.silent());
    c.poll(Some(two.address()), 1000);
    two.asked();
}

// (a game's start starts its clock again, and the client outlives it)
#[test]
fn a_clock_started_again_forgets_the_old_runs_sample() {
    let (server, mut c) = (Server::new(), Client::default());
    c.poll(Some(server.address()), 600_000);
    server.send(server.asked(), 0, 1.0);
    assert!(until(&mut c, server.address(), 600_010, 1.0));
    assert_eq!(c.poll(Some(server.address()), 5), None);
    server.asked();
}

#[test]
fn a_server_that_starts_later_is_found() {
    let at = Server::new().address(); // (closed at once: Linux answers "connection refused")
    let mut c = Client::default();
    for now in (0..3000).step_by(100) {
        assert_eq!(c.poll(Some(at), now), None);
    }
    let server = Server(std::net::UdpSocket::bind(at).unwrap());
    server.0.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
    c.poll(Some(at), 4000);
    server.send(server.asked(), 0, 1.0);
    assert!(until(&mut c, at, 4010, 1.0));
}

#[test]
fn readings_no_controller_makes_are_ignored() {
    assert!(parse_data(&packet(0, [65.0, 0.0, 0.0], [0.0; 3])).is_none(), "65 g");
    assert!(parse_data(&packet(0, [0.0; 3], [0.0, 1.0e20, 0.0])).is_none(), "1e20 degrees a second");
    assert!(parse_data(&packet(0, [16.0, 0.0, 0.0], [4000.0, 0.0, 0.0])).is_some(), "a controller's ranges");
}

// (Another DSU server's golden pad data: another implementation's bytes, not this test's own)
#[test]
fn another_servers_golden_packet_is_read() {
    let hex = concat!(
        "44535553e903540081d2bf817856341202001000000202010000000000000001",
        "040302010000000080808080000000000000000000000000000000000000000000000000",
        "08070605040302010000803f000000c00000003f000080c000000041000080c1",
    );
    let bytes: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
    // (its sample: accelerometer 1, -2, 0.5 g; pitch -4, yaw 8, roll -16 degrees a second)
    let s = parse_data(&bytes).unwrap();
    assert_eq!(s.accel, [-G, 2.0 * G, -0.5 * G]);
    assert_eq!(s.gyro, [-4.0f32, -8.0, 16.0].map(f32::to_radians));
}

// (a poll that comes late finds what queued meanwhile: old turns, which must not stand for the motion now)
#[test]
fn readings_queued_across_a_pause_are_dropped() {
    let (server, mut c) = (Server::new(), Client::default());
    c.poll(Some(server.address()), 0);
    let peer = server.asked();
    server.send(peer, 0, 1.0);
    assert!(until(&mut c, server.address(), 10, 1.0));
    for _ in 0..100 {
        server.send(peer, 0, 2.0); // (more than one poll reads)
    }
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(c.poll(Some(server.address()), 600), None);
    assert_eq!(c.poll(Some(server.address()), 610), None, "nor the rest of the backlog");
    server.send(peer, 0, 3.0);
    assert!(until(&mut c, server.address(), 620, 3.0));
}

// (the game's filter learns each source's own gyroscope bias: a server or a slot is told apart from another)
#[test]
fn the_source_tells_servers_and_slots_apart() {
    let (one, two, mut c) = (Server::new(), Server::new(), Client::default());
    let mut source = |server: &Server, start: u64, slot: u8| {
        let at = server.address();
        c.poll(None, start);
        c.poll(Some(at), start + 1);
        server.send(server.asked(), slot, 1.0);
        assert!(until(&mut c, at, start + 10, 1.0));
        c.poll(Some(at), start + 10).unwrap().source
    };
    let first = source(&one, 0, 0);
    assert_ne!(first, 0, "0 is the pad's own sensors");
    assert_eq!(source(&one, 2000, 0), first, "the same one again");
    assert_ne!(source(&one, 4000, 1), first, "another slot");
    assert_ne!(source(&two, 6000, 0), first, "another server");
}
