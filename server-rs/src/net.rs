use std::net::{IpAddr, UdpSocket};

/// The address devices on the local network can reach this machine at: the
/// one the OS would use for outgoing traffic. Connecting a UDP socket sends
/// no packets.
pub fn lan_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}
