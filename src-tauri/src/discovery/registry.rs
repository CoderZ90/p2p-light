use super::protocol::Device;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    net::IpAddr,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub const EXPIRY: Duration = Duration::from_secs(16);
const VPN_EXPIRY: Duration = Duration::from_secs(65);
const LIMIT: usize = 256;

#[derive(Clone, Serialize)]
pub struct Peer {
    #[serde(flatten)]
    pub device: Device,
    pub address: IpAddr,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub via_vpn: bool,
}

impl Peer {
    pub fn has_transfer(&self) -> bool {
        self.device.transfer_port.is_some() && self.device.transfer_fingerprint.is_some()
    }

    fn expiry(&self) -> Duration {
        if self.via_vpn {
            VPN_EXPIRY
        } else {
            EXPIRY
        }
    }
}

#[derive(Default)]
pub struct Registry(BTreeMap<Uuid, (Peer, Instant)>);

impl Registry {
    pub fn find(&self, id: Uuid) -> Option<&Peer> {
        self.0
            .get(&id)
            .and_then(|(peer, seen)| (seen.elapsed() < peer.expiry()).then_some(peer))
    }
    pub fn observe(&mut self, device: Device, address: IpAddr, now: Instant) {
        self.observe_peer(device, address, now, false);
    }

    pub fn observe_vpn(&mut self, device: Device, address: IpAddr, now: Instant) {
        self.expire(now);
        self.observe_peer(device, address, now, true);
    }

    fn observe_peer(&mut self, device: Device, address: IpAddr, now: Instant, via_vpn: bool) {
        if self.0.len() < LIMIT || self.0.contains_key(&device.id) {
            self.0.insert(
                device.id,
                (
                    Peer {
                        device,
                        address,
                        via_vpn,
                    },
                    now,
                ),
            );
        }
    }

    pub fn expire(&mut self, now: Instant) {
        self.0
            .retain(|_, (peer, seen)| now.duration_since(*seen) < peer.expiry());
    }

    pub fn peers(&self) -> Vec<Peer> {
        self.0
            .values()
            .filter(|(peer, seen)| seen.elapsed() < peer.expiry())
            .map(|(peer, _)| peer.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refresh_moves_address_and_extends_lifetime_at_capacity() {
        let now = Instant::now();
        let mut registry = Registry::default();
        let mut device = Device {
            id: Uuid::new_v4(),
            name: "a".into(),
            platform: "linux".into(),
            is_laptop: false,
            transfer_port: None,
            transfer_fingerprint: None,
            transfer_batch: None,
        };
        let addr = "192.0.2.1".parse().unwrap();
        for _ in 0..LIMIT {
            device.id = Uuid::new_v4();
            registry.observe(device.clone(), addr, now);
        }
        let mut extra = device.clone();
        extra.id = Uuid::new_v4();
        registry.observe(extra, addr, now);
        let moved = "192.0.2.2".parse().unwrap();
        registry.observe(device, moved, now + Duration::from_secs(4));
        assert_eq!(registry.peers().len(), LIMIT);
        registry.expire(now + EXPIRY);
        assert_eq!(registry.peers()[0].address, moved);
        registry.expire(now + EXPIRY + Duration::from_secs(4));
        assert!(registry.peers().is_empty());
    }

    #[test]
    fn vpn_entries_have_a_bounded_lifetime_longer_than_lan() {
        let now = Instant::now();
        let mut registry = Registry::default();
        let device = Device {
            id: Uuid::new_v4(),
            name: "desk".into(),
            platform: "windows".into(),
            is_laptop: false,
            transfer_port: Some(47731),
            transfer_fingerprint: Some("0123456789abcdef0123456789abcdef".into()),
            transfer_batch: Some(true),
        };
        registry.observe_vpn(device.clone(), "100.64.1.2".parse().unwrap(), now);
        registry.expire(now + EXPIRY);
        assert!(registry.find(device.id).unwrap().via_vpn);
        registry.expire(now + VPN_EXPIRY);
        assert!(registry.find(device.id).is_none());
    }
}
