use std::net::IpAddr;

#[cfg(desktop)]
mod cli;
#[cfg(desktop)]
mod tailscale;
#[cfg(desktop)]
mod wireguard;

#[cfg(desktop)]
const MAX_PEERS: usize = 48;

pub(super) fn tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]),
        IpAddr::V6(ip) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}
