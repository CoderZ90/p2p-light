use std::net::IpAddr;

#[cfg(desktop)]
mod cli;
#[cfg(desktop)]
mod tailscale;
#[cfg(desktop)]
mod wireguard;

#[cfg(desktop)]
const MAX_PEERS: usize = 48;

#[cfg(desktop)]
pub(super) async fn discover(shared: super::Shared, local: uuid::Uuid) {
    use futures_util::{stream, StreamExt};
    use std::{
        collections::HashSet,
        time::{Duration, Instant},
    };
    let mut interval = tokio::time::interval(Duration::from_secs(20));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let (tailscale, wireguard) = tokio::join!(tailscale::peers(), wireguard::peers());
        let mut unique = HashSet::new();
        let addresses = tailscale
            .into_iter()
            .chain(wireguard)
            .filter(|address| unique.insert(*address))
            .take(MAX_PEERS);
        let mut peers = stream::iter(addresses)
            .map(|ip| async move { (super::direct::probe_vpn(ip, local, true).await, ip) })
            .buffer_unordered(8);
        while let Some((device, ip)) = peers.next().await {
            if let Some(device) = device {
                shared
                    .lock()
                    .await
                    .vpn_registry
                    .observe_vpn(device, ip, Instant::now());
            }
        }
    }
}

pub(super) fn tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]),
        IpAddr::V6(ip) => ip.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}
