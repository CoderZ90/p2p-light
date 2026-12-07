use std::{net::IpAddr, path::PathBuf};

pub(super) fn parse(bytes: &[u8]) -> Vec<IpAddr> {
    let Ok(rows) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    rows.lines()
        .filter_map(|row| {
            let mut columns = row.splitn(3, '\t');
            columns.next()?;
            columns.next()?;
            columns.next()
        })
        .flat_map(|routes| {
            routes.split(|character: char| character.is_ascii_whitespace() || character == ',')
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_host_routes_without_expanding_subnets_or_using_public_endpoints() {
        let input = b"wg0\tpeer1\t10.23.1.2/32 10.24.0.0/16 fd00::2/128 8.8.8.8/32\nwg1\tpeer2\t192.168.1.4/32, fd00::5/128\nwg1\tpeer3\t(none)\n";
        let want = ["10.23.1.2", "fd00::2", "192.168.1.4", "fd00::5"]
            .map(|ip| ip.parse::<IpAddr>().unwrap());
        assert_eq!(parse(input), want);
    }
}

pub(super) async fn peers() -> Vec<IpAddr> {
    #[cfg(windows)]
    let paths = std::env::var_os("ProgramFiles")
        .map(|base| PathBuf::from(base).join("WireGuard/wg.exe"))
        .into_iter();
    #[cfg(target_os = "macos")]
    let paths = ["/opt/homebrew/bin/wg", "/usr/local/bin/wg"]
        .map(PathBuf::from)
        .into_iter();
    #[cfg(all(unix, not(target_os = "macos")))]
    let paths = ["/usr/bin/wg", "/usr/local/bin/wg"]
        .map(PathBuf::from)
        .into_iter();
    if let Some(path) = paths
        .filter(|path| path.is_absolute())
        .find(|path| path.is_file())
    {
        if let Some(bytes) =
            super::cli::read(&path, &["show", "all", "allowed-ips"], 64 * 1024).await
        {
            return parse(&bytes);
        }
    }
    Vec::new()
}
