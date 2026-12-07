use std::{net::IpAddr, path::PathBuf};

pub(super) fn parse(bytes: &[u8]) -> Vec<IpAddr> {
    let Ok(rows) = std::str::from_utf8(bytes) else { return Vec::new(); };
    rows.lines().filter_map(|row| {
        let mut columns = row.splitn(3, '\t');
        columns.next()?;
        columns.next()?;
        columns.next()
    })
    .flat_map(|routes| routes.split(','))
    .filter_map(|route| {
        let (address, prefix) = route.trim().split_once('/')?;
        let address = address.parse::<IpAddr>().ok()?;
        // Host routes supplied by the VPN peer list only. Never expand a subnet.
        match address {
            IpAddr::V4(ip) if prefix == "32" && ip.is_private() => Some(address),
            IpAddr::V6(ip) if prefix == "128" && ip.is_unique_local() => Some(address),
            _ => None,
        }
    })
    .take(super::MAX_PEERS)
    .collect()
}

pub(super) async fn peers() -> Vec<IpAddr> {
    #[cfg(windows)]
    let paths = std::env::var_os("ProgramFiles")
        .map(|base| PathBuf::from(base).join("WireGuard/wg.exe"))
        .into_iter();
    #[cfg(target_os = "macos")]
    let paths = ["/opt/homebrew/bin/wg", "/usr/local/bin/wg"].map(PathBuf::from).into_iter();
    #[cfg(all(unix, not(target_os = "macos")))]
    let paths = ["/usr/bin/wg", "/usr/local/bin/wg"].map(PathBuf::from).into_iter();
    if let Some(path) = paths.filter(|path| path.is_absolute()).find(|path| path.is_file()) {
        if let Some(bytes) = super::cli::read(&path, &["show", "all", "allowed-ips"], 64 * 1024).await {
            return parse(&bytes);
        }
    }
    Vec::new()
}
