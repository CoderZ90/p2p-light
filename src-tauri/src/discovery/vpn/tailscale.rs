use serde::Deserialize;
use std::{collections::BTreeMap, net::IpAddr, path::PathBuf};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Status {
    backend_state: String,
    #[serde(default)]
    peer: Option<BTreeMap<String, Peer>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_online_tailnet_addresses() {
        let input = br#"{"BackendState":"Running","Peer":{
            "one":{"Online":true,"TailscaleIPs":["100.64.1.3","fd7a:115c:a1e0::1","192.168.1.1"]},
            "two":{"Online":false,"TailscaleIPs":["100.64.1.4"]}
        }}"#;
        let want = ["100.64.1.3", "fd7a:115c:a1e0::1"].map(|ip| ip.parse::<IpAddr>().unwrap());
        assert_eq!(parse(input).unwrap(), want);
        assert!(parse(br#"{"BackendState":"Stopped"}"#).is_none());
        assert!(parse(br#"{"BackendState":"Running","Peer":null}"#)
            .unwrap()
            .is_empty());
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Peer {
    #[serde(default)]
    online: bool,
    #[serde(rename = "TailscaleIPs")]
    addresses: Option<Vec<IpAddr>>,
}

pub(super) fn parse(bytes: &[u8]) -> Option<Vec<IpAddr>> {
    let status: Status = serde_json::from_slice(bytes).ok()?;
    if status.backend_state != "Running" {
        return None;
    }
    Some(
        status
            .peer
            .unwrap_or_default()
            .into_values()
            .filter(|peer| peer.online)
            .flat_map(|peer| peer.addresses.unwrap_or_default())
            .filter(|ip| super::tailscale_ip(*ip))
            .take(super::MAX_PEERS)
            .collect(),
    )
}

pub(super) async fn peers() -> Vec<IpAddr> {
    #[cfg(windows)]
    let paths = std::env::var_os("ProgramFiles")
        .map(|base| PathBuf::from(base).join("Tailscale/tailscale.exe"))
        .into_iter();
    #[cfg(target_os = "macos")]
    let paths = [
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/opt/homebrew/bin/tailscale",
        "/usr/local/bin/tailscale",
    ]
    .map(PathBuf::from)
    .into_iter();
    #[cfg(all(unix, not(target_os = "macos")))]
    let paths = ["/usr/bin/tailscale", "/usr/local/bin/tailscale"]
        .map(PathBuf::from)
        .into_iter();
    if let Some(path) = paths
        .filter(|path| path.is_absolute())
        .find(|path| path.is_file())
    {
        if let Some(bytes) = super::cli::read(&path, &["status", "--json"], 512 * 1024).await {
            return parse(&bytes).unwrap_or_default();
        }
    }
    Vec::new()
}
