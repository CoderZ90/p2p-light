use super::protocol::{self, Device, MAX_BYTES};
use super::{Shared, TransferPeer};
use crate::transfer::Transfers;
use serde::Serialize;
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Instant,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    time::{timeout, Duration},
};
use uuid::Uuid;

const LOOKUP_PORT: u16 = 47732;
const VPN_RETURN: u8 = 0xa1;

pub(super) async fn announce_by_ip(beacon: &[u8], discovery: Shared, local: Uuid) {
    let result = match crate::net::listen(LOOKUP_PORT) {
        Ok(socket) => serve_addresses(socket, beacon, Some((discovery, local))).await,
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        eprintln!("Manual IP discovery unavailable: {error}");
    }
}

async fn serve_addresses(
    socket: std::net::TcpListener,
    beacon: &[u8],
    discovery: Option<(Shared, Uuid)>,
) -> std::io::Result<()> {
    socket.set_nonblocking(true)?;
    let listener = TcpListener::from_std(socket)?;
    let slots = Arc::new(Semaphore::new(4));
    loop {
        let (mut client, source) = listener.accept().await?;
        // Same public metadata as LAN discovery; no codes or file data.
        let sent = timeout(Duration::from_secs(1), async {
            client.write_all(beacon).await?;
            client.shutdown().await
        })
        .await;
        let source = source.ip().to_canonical();
        if matches!(sent, Ok(Ok(())))
            && super::vpn::tailscale_ip(source)
            && client
                .local_addr()
                .is_ok_and(|address| super::vpn::tailscale_ip(address.ip().to_canonical()))
        {
            if let (Some((shared, local)), Ok(permit)) =
                (&discovery, slots.clone().try_acquire_owned())
            {
                let (shared, local) = (shared.clone(), *local);
                tokio::spawn(async move {
                    let _permit = permit;
                    if matches!(
                        timeout(Duration::from_millis(250), client.read_u8()).await,
                        Ok(Ok(VPN_RETURN))
                    ) {
                        // Derive the callback address from the connection, never from supplied data.
                        if let Some(device) = probe_vpn(source, local, false).await {
                            shared.lock().await.vpn_registry.observe_vpn(
                                device,
                                source,
                                Instant::now(),
                            );
                        }
                    }
                });
            }
        }
    }
}

async fn lookup(endpoint: SocketAddr, local: Uuid) -> Result<TransferPeer, String> {
    let device = lookup_device(endpoint, local, false).await?;
    transfer_peer(device, endpoint.ip())
}

async fn lookup_device(
    endpoint: SocketAddr,
    local: Uuid,
    request_return: bool,
) -> Result<Device, String> {
    let read = async {
        let mut socket = TcpStream::connect(endpoint).await?;
        let mut bytes = Vec::new();
        (&mut socket)
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .await?;
        if request_return
            && super::vpn::tailscale_ip(endpoint.ip())
            && protocol::decode(&bytes, local).is_some()
        {
            let _ = socket.write_u8(VPN_RETURN).await;
        }
        Ok::<_, std::io::Error>(bytes)
    };
    let bytes = timeout(Duration::from_secs(4), read)
        .await
        .map_err(|_| "Connection timed out. Check the LAN or VPN route and TCP port 47732 on the receiver.")?
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::ConnectionRefused =>
                "TCP port 47732 refused the connection. Open Airpeer on the receiver or paste its connection link.",
            _ => "Could not read from the receiver. Check the IP address, network route, and firewall.",
        })?;
    protocol::decode(&bytes, local)
        .ok_or("This address did not return another Airpeer device.".into())
}

fn transfer_peer(device: Device, ip: IpAddr) -> Result<TransferPeer, String> {
    Ok(TransferPeer {
        id: device.id,
        name: device.name,
        address: SocketAddr::new(
            ip,
            device
                .transfer_port
                .ok_or("The receiver is unavailable for transfers.")?,
        ),
        fingerprint: device
            .transfer_fingerprint
            .ok_or("The receiver has no certificate fingerprint.")?,
        supports_batch: device.transfer_batch == Some(true),
    })
}

pub(super) async fn probe_vpn(ip: IpAddr, local: Uuid, request_return: bool) -> Option<Device> {
    let probe = async {
        let device = lookup_device(SocketAddr::new(ip, LOOKUP_PORT), local, request_return)
            .await
            .ok()?;
        let peer = transfer_peer(device.clone(), ip).ok()?;
        check_transfer_endpoint(&peer).await.ok()?;
        Some(device)
    };
    timeout(Duration::from_secs(2), probe).await.ok().flatten()
}

async fn check_transfer_endpoint(peer: &TransferPeer) -> Result<(), String> {
    let result = crate::transfer::tls::client(&peer.fingerprint)?
        .get(format!("https://{}/", peer.address))
        .timeout(Duration::from_secs(4))
        .send()
        .await;
    let Err(error) = result else { return Ok(()) };
    let mut cause: Option<&dyn std::error::Error> = Some(&error);
    while let Some(detail) = cause {
        if matches!(
            detail.downcast_ref::<rustls::Error>(),
            Some(rustls::Error::InvalidCertificate(
                rustls::CertificateError::ApplicationVerificationFailure
            ))
        ) {
            return Err("The receiver’s certificate does not match. Verify the device and get a fresh connection link.".into());
        }
        // Some TLS backends wrap the certificate error in an I/O error.
        cause = match detail.downcast_ref::<std::io::Error>() {
            Some(io) => io.get_ref().map(|inner| inner as &dyn std::error::Error),
            None => detail.source(),
        };
    }
    Err(format!(
        "Could not open an encrypted connection on TCP port {}. Check the receiver’s firewall and get a fresh connection link.",
        peer.address.port()
    ))
}

const PREFIX: &str = "airpeer://";

fn usable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            !(ip.is_unspecified() || ip.is_loopback() || ip.is_multicast() || ip.is_broadcast())
        }
        IpAddr::V6(ip) => {
            !(ip.is_unspecified()
                || ip.is_loopback()
                || ip.is_multicast()
                || ip.is_unicast_link_local()
                || ip.to_ipv4_mapped().is_some())
        }
    }
}

#[derive(Serialize)]
pub struct ConnectionLink {
    address: IpAddr,
    adapter: String,
    link: String,
}

#[tauri::command]
pub async fn connection_links(
    state: tauri::State<'_, Shared>,
    transfers: tauri::State<'_, Transfers>,
) -> Result<Vec<ConnectionLink>, String> {
    let local = state
        .lock()
        .await
        .local
        .clone()
        .ok_or("Device identity is loading.")?;
    let (port, pin) = local
        .transfer_port
        .zip(local.transfer_fingerprint)
        .ok_or("File transfers are unavailable.")?;
    let ipv6 = transfers.listens_on_ipv6();
    let mut addresses: Vec<_> = if_addrs::get_if_addrs()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|interface| interface.is_oper_up())
        .filter_map(|interface| {
            let address = interface.ip();
            (usable(address) && (address.is_ipv4() || ipv6)).then_some((address, interface.name))
        })
        .collect();
    addresses.sort_unstable();
    addresses.dedup();
    Ok(addresses
        .into_iter()
        .map(|(address, adapter)| ConnectionLink {
            address,
            adapter,
            link: format!(
                "{PREFIX}{}/{}/{pin}",
                SocketAddr::new(address, port),
                local.id
            ),
        })
        .collect())
}

fn parse(link: &str, local: Uuid) -> Option<TransferPeer> {
    if link.len() > 200 {
        return None;
    }
    let mut parts = link.trim().strip_prefix(PREFIX)?.split('/');
    let address: SocketAddr = parts.next()?.parse().ok()?;
    let id = Uuid::parse_str(parts.next()?).ok()?;
    let pin = parts.next()?;
    if parts.next().is_some()
        || address.port() == 0
        || !usable(address.ip())
        || matches!(address, SocketAddr::V6(a) if a.scope_id() != 0)
        || id.is_nil()
        || id == local
        || pin.len() != 32
        || !pin.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some(TransferPeer {
        id,
        address,
        fingerprint: pin.to_ascii_lowercase(),
        name: address.ip().to_string(),
        supports_batch: true,
    })
}

#[derive(Serialize)]
pub struct DirectDevice {
    id: Uuid,
    name: String,
    transfer_batch: bool,
}

#[tauri::command]
pub async fn open_connection_link(
    state: tauri::State<'_, Shared>,
    link: String,
) -> Result<DirectDevice, String> {
    let local = state
        .lock()
        .await
        .local
        .as_ref()
        .ok_or("Device identity is loading.")?
        .id;
    let input = link.trim();
    let peer = if input.starts_with(PREFIX) {
        parse(input, local).ok_or("Paste a connection link from another Airpeer device.")?
    } else {
        let ip = input
            .parse::<IpAddr>()
            .ok()
            .filter(|ip| usable(*ip))
            .ok_or("Enter the receiver’s IPv4 or IPv6 address, or paste its Airpeer link.")?;
        lookup(SocketAddr::new(ip, LOOKUP_PORT), local).await?
    };
    check_transfer_endpoint(&peer).await?;
    // A separate handle keeps LAN beacons and subsequent invites from redirecting this draft.
    let device = DirectDevice {
        id: Uuid::new_v4(),
        name: peer.name.clone(),
        transfer_batch: peer.supports_batch,
    };
    state.lock().await.direct = Some((device.id, peer));
    Ok(device)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn diagnoses_a_certificate_mismatch() {
        let receiver = Transfers::default();
        let (port, fingerprint) = receiver.listen("Receiver".into()).await.unwrap();
        let mut peer = TransferPeer {
            id: Uuid::new_v4(),
            name: "Receiver".into(),
            address: SocketAddr::from(([127, 0, 0, 1], port)),
            fingerprint,
            supports_batch: true,
        };
        assert!(check_transfer_endpoint(&peer).await.is_ok());
        peer.fingerprint = "0".repeat(32);
        let message = check_transfer_endpoint(&peer).await.unwrap_err();
        assert!(message.contains("certificate does not match"), "{message}");
    }

    #[tokio::test]
    #[ignore = "requires IPv4 and IPv6 loopback TCP"]
    async fn manual_lookup_uses_the_entered_address_and_advertised_transfer_port() {
        let receiver = protocol::Device {
            id: Uuid::new_v4(),
            name: "Receiver".into(),
            platform: "test".into(),
            is_laptop: false,
            transfer_port: Some(45678),
            transfer_fingerprint: Some("0123456789abcdef0123456789abcdef".into()),
            transfer_batch: Some(true),
        };
        let beacon = protocol::encode(receiver.clone()).unwrap();
        let socket = crate::net::listen(0).unwrap();
        let port = socket.local_addr().unwrap().port();
        let server = tokio::spawn(async move { serve_addresses(socket, &beacon, None).await });
        for ip in ["127.0.0.1", "::1"] {
            let endpoint = SocketAddr::new(ip.parse().unwrap(), port);
            let peer = lookup(endpoint, Uuid::new_v4()).await.unwrap();
            assert_eq!(peer.address, SocketAddr::new(endpoint.ip(), 45678));
            assert_eq!(peer.id, receiver.id);
            assert_eq!(
                Some(&peer.fingerprint),
                receiver.transfer_fingerprint.as_ref()
            );
            assert!(peer.supports_batch);
            assert!(lookup(endpoint, receiver.id).await.is_err());
        }
        server.abort();
    }

    #[tokio::test]
    #[ignore = "requires loopback TCP"]
    async fn manual_lookup_rejects_an_oversized_response() {
        let socket = crate::net::listen(0).unwrap();
        let endpoint = SocketAddr::from(([127, 0, 0, 1], socket.local_addr().unwrap().port()));
        let server =
            tokio::spawn(
                async move { serve_addresses(socket, &[b'x'; MAX_BYTES + 1], None).await },
            );
        assert!(lookup(endpoint, Uuid::new_v4()).await.is_err());
        server.abort();
    }
    #[test]
    fn validates_pinned_direct_destinations() {
        let local = Uuid::new_v4();
        let peer = Uuid::new_v4();
        let pin = "0123456789abcdef0123456789abcdef";
        for endpoint in [
            "169.254.23.42:1234",
            "192.168.50.2:1234",
            "100.64.1.2:1234",
            "[fd00::2]:1234",
        ] {
            let link = format!("{PREFIX}{endpoint}/{peer}/{pin}");
            assert_eq!(parse(&link, local).unwrap().address.to_string(), endpoint);
            assert!(parse(&link, peer).is_none());
            assert!(parse(&(link + "/other"), local).is_none());
        }
        for endpoint in [
            "100.64.1.2:0",
            "127.0.0.1:443",
            "[::ffff:127.0.0.1]:1234",
            "[ff02::1]:1234",
            "example.org:443",
        ] {
            assert!(parse(&format!("{PREFIX}{endpoint}/{peer}/{pin}"), local).is_none());
        }
    }
}
