use super::{Shared, TransferPeer};
use crate::transfer::Transfers;
use serde::Serialize;
use std::net::{IpAddr, SocketAddr};
use uuid::Uuid;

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
        .map(|interface| interface.ip())
        .filter(|ip| usable(*ip) && (ip.is_ipv4() || ipv6))
        .collect();
    addresses.sort_unstable();
    addresses.dedup();
    Ok(addresses
        .into_iter()
        .map(|address| ConnectionLink {
            address,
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
    let mut state = state.lock().await;
    let local = state.local.as_ref().ok_or("Device identity is loading.")?;
    let peer =
        parse(&link, local.id).ok_or("Paste a connection link from another Airpeer device.")?;
    // A separate handle keeps LAN beacons and subsequent invites from redirecting this draft.
    let device = DirectDevice {
        id: Uuid::new_v4(),
        name: peer.name.clone(),
        transfer_batch: true,
    };
    state.direct = Some((device.id, peer));
    Ok(device)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_pinned_vpn_destinations() {
        let local = Uuid::new_v4();
        let peer = Uuid::new_v4();
        let pin = "0123456789abcdef0123456789abcdef";
        for endpoint in ["100.64.1.2:1234", "[fd00::2]:1234"] {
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
