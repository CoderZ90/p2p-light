pub mod direct;
pub mod protocol;
mod registry;
mod vpn;

use protocol::{Device, MAX_BYTES};
use registry::{Peer, Registry};
use serde::Serialize;
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    net::UdpSocket,
    sync::Mutex,
    time::{self, MissedTickBehavior},
};

const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 77, 31);
const PORT: u16 = 47731;
const HEARTBEAT: Duration = Duration::from_secs(4);

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    #[ignore = "requires an IPv4 subnet with broadcast support"]
    async fn discovery_socket_receives_subnet_broadcast_without_joining_multicast() {
        let address = interfaces()
            .unwrap()
            .into_values()
            .flatten()
            .next()
            .expect("an IPv4 subnet broadcast address");
        let receiver = open(0).unwrap();
        let sender = open(0).unwrap();
        let port = receiver.local_addr().unwrap().port();
        let device = Device {
            id: Uuid::new_v4(),
            name: "Broadcast smoke test".into(),
            platform: "test".into(),
            is_laptop: false,
            transfer_port: None,
            transfer_fingerprint: None,
            transfer_batch: None,
        };
        let beacon = protocol::encode(device.clone()).unwrap();
        sender
            .send_to(&beacon, SocketAddrV4::new(address, port))
            .await
            .unwrap();
        let mut bytes = [0; MAX_BYTES];
        let (size, _) = time::timeout(Duration::from_secs(3), receiver.recv_from(&mut bytes))
            .await
            .expect("broadcast should reach the listener")
            .unwrap();
        assert_eq!(
            protocol::decode(&bytes[..size], Uuid::nil()).unwrap().id,
            device.id
        );
    }

    #[tokio::test]
    #[ignore = "requires an IPv4 multicast-capable interface"]
    async fn two_instances_discover_each_other_and_expire() {
        let a = Device {
            id: Uuid::new_v4(),
            name: "Smoke A".into(),
            platform: "test".into(),
            is_laptop: false,
            transfer_port: None,
            transfer_fingerprint: None,
            transfer_batch: None,
        };
        let mut b = a.clone();
        b.id = Uuid::new_v4();
        b.name = "Smoke B".into();
        let first = Shared::default();
        let second = Shared::default();
        let first_task = tokio::spawn(run(first.clone(), Ok(a.clone())));
        let second_task = tokio::spawn(run(second.clone(), Ok(b.clone())));
        time::timeout(Duration::from_secs(12), async {
            loop {
                let left = first.lock().await.snapshot();
                let right = second.lock().await.snapshot();
                assert!(!left.peers.iter().any(|p| p.device.id == a.id));
                if left.peers.iter().any(|p| p.device.id == b.id)
                    && right.peers.iter().any(|p| p.device.id == a.id)
                {
                    break;
                }
                time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("two local multicast listeners should discover one another");
        second_task.abort();
        let _ = second_task.await;
        time::sleep(registry::EXPIRY + HEARTBEAT + Duration::from_secs(1)).await;
        assert!(!first
            .lock()
            .await
            .snapshot()
            .peers
            .iter()
            .any(|p| p.device.id == b.id));
        first_task.abort();
    }
}

#[derive(Default)]
pub struct State {
    direct: Option<(uuid::Uuid, TransferPeer)>,
    local: Option<Device>,
    error: Option<String>,
    active: bool,
    registry: Registry,
    vpn_registry: Registry,
}
pub type Shared = Arc<Mutex<State>>;

#[derive(Serialize)]
pub struct Snapshot {
    local: Option<Device>,
    active: bool,
    error: Option<String>,
    peers: Vec<Peer>,
}

#[derive(Clone)]
pub struct TransferPeer {
    pub id: uuid::Uuid,
    pub name: String,
    pub address: SocketAddr,
    pub fingerprint: String,
    pub supports_batch: bool,
}

impl State {
    pub fn transfer_destination(&self, id: uuid::Uuid) -> Option<(Device, TransferPeer)> {
        let local = self.local.as_ref()?;
        if local.id == id {
            return None;
        }
        if let Some((_, peer)) = self.direct.as_ref().filter(|(handle, _)| *handle == id) {
            return Some((local.clone(), peer.clone()));
        }
        let peer = self
            .registry
            .find(id)
            .filter(|peer| peer.has_transfer())
            .or_else(|| self.vpn_registry.find(id))?;
        let port = peer.device.transfer_port?;
        let fingerprint = peer.device.transfer_fingerprint.clone()?;
        Some((
            local.clone(),
            TransferPeer {
                id,
                name: peer.device.name.clone(),
                address: SocketAddr::new(peer.address, port),
                fingerprint,
                supports_batch: peer.device.transfer_batch == Some(true),
            },
        ))
    }

    pub fn snapshot(&self) -> Snapshot {
        let mut peers = self.registry.peers();
        let mut vpn = self.vpn_registry.peers();
        let vpn_available = !vpn.is_empty();
        if vpn_available {
            let lan_ids: BTreeSet<_> = peers
                .iter()
                .filter(|peer| peer.has_transfer())
                .map(|peer| peer.device.id)
                .collect();
            vpn.retain(|peer| !lan_ids.contains(&peer.device.id));
            let vpn_ids: BTreeSet<_> = vpn.iter().map(|peer| peer.device.id).collect();
            peers.retain(|peer| !vpn_ids.contains(&peer.device.id));
            peers.extend(vpn);
        }
        Snapshot {
            local: self.local.clone(),
            active: self.active || vpn_available,
            error: if vpn_available {
                None
            } else {
                self.error.clone()
            },
            peers,
        }
    }
}

fn open(port: u16) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into())?;
    socket.set_broadcast(true)?;
    socket.set_ttl_v4(1)?;
    socket.set_multicast_ttl_v4(1)?;
    socket.set_nonblocking(true)?;
    UdpSocket::from_std(socket.into())
}

fn interfaces() -> io::Result<BTreeMap<Ipv4Addr, Option<Ipv4Addr>>> {
    Ok(if_addrs::get_if_addrs()?
        .into_iter()
        .filter(|interface| interface.is_oper_up())
        .filter_map(|interface| match interface.addr {
            if_addrs::IfAddr::V4(addr) if !addr.ip.is_loopback() && !addr.ip.is_unspecified() => {
                // Use the address's own prefix. A Windows adapter can list several
                // matching prefixes, including the host route and default route.
                let broadcast = (1..=30).contains(&addr.prefixlen).then(|| {
                    let host_bits = u32::MAX >> addr.prefixlen;
                    Ipv4Addr::from(u32::from(addr.ip) | host_bits)
                });
                Some((addr.ip, broadcast))
            }
            _ => None,
        })
        .collect())
}

async fn announce(
    socket: &UdpSocket,
    joined: &mut BTreeSet<Ipv4Addr>,
    beacon: &[u8],
) -> io::Result<()> {
    let interfaces = interfaces()?;

    joined.retain(|ip| {
        if interfaces.contains_key(ip) {
            return true;
        }
        let _ = socket.leave_multicast_v4(GROUP, *ip);
        false
    });

    let mut sent = false;
    let mut broadcasts = BTreeSet::new();
    for (ip, broadcast) in interfaces {
        if !joined.contains(&ip) && socket.join_multicast_v4(GROUP, ip).is_ok() {
            joined.insert(ip);
        }
        if joined.contains(&ip) && SockRef::from(socket).set_multicast_if_v4(&ip).is_ok() {
            sent |= socket
                .send_to(beacon, SocketAddrV4::new(GROUP, PORT))
                .await
                .is_ok();
        }
        if let Some(address) =
            broadcast.filter(|address| *address != ip && broadcasts.insert(*address))
        {
            sent |= socket
                .send_to(beacon, SocketAddrV4::new(address, PORT))
                .await
                .is_ok();
        }
    }
    if sent {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::NetworkUnreachable,
            "no IPv4 adapter could announce discovery",
        ))
    }
}

async fn session(shared: &Shared, local: &Device, beacon: &[u8]) -> io::Result<()> {
    let socket = open(PORT)?;
    let mut joined = BTreeSet::new();
    let mut beat = time::interval(HEARTBEAT);
    beat.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // Windows may return WSAEMSGSIZE for a short buffer. Receive a full UDP
    // datagram, then enforce the much smaller wire limit before parsing.
    let mut buffer = vec![0u8; 65536];
    loop {
        tokio::select! {
            _ = beat.tick() => {
                announce(&socket, &mut joined, beacon).await?;
                let mut state = shared.lock().await;
                state.active = true;
                state.error = None;
                state.registry.expire(Instant::now());
            }
            result = socket.recv_from(&mut buffer) => {
                let (n, source) = result?;
                if n <= MAX_BYTES {
                    if let Some(device) = protocol::decode(&buffer[..n], local.id) {
                        shared.lock().await.registry.observe(device, source.ip(), Instant::now());
                    }
                }
            }
        }
    }
}

pub async fn run(shared: Shared, identity: Result<Device, String>) {
    let local = match identity {
        Ok(local) => local,
        Err(error) => {
            shared.lock().await.error = Some(error);
            return;
        }
    };
    shared.lock().await.local = Some(local.clone());
    let beacon = match protocol::encode(local.clone()) {
        Ok(bytes) => bytes,
        Err(err) => {
            shared.lock().await.error = Some(err.to_string());
            return;
        }
    };
    #[cfg(desktop)]
    tokio::spawn(vpn::discover(shared.clone(), local.id));
    tokio::join!(
        direct::announce_by_ip(&beacon, shared.clone(), local.id),
        run_lan(&shared, &local, &beacon)
    );
}

async fn run_lan(shared: &Shared, local: &Device, beacon: &[u8]) {
    loop {
        if let Err(err) = session(shared, local, beacon).await {
            let mut state = shared.lock().await;
            state.error = Some(format!(
                "Discovery unavailable ({err}). Retrying in four seconds."
            ));
            state.active = false;
            state.registry = Registry::default();
        }
        time::sleep(HEARTBEAT).await;
    }
}
