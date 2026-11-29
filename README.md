# AirMesh

AirMesh discovers other AirMesh desktops and sends files over the local network. Launch the app on two machines on the same LAN and leave both open. Within a few seconds, each should list the other's name, platform and source IP address. The packaged application embeds its interface and uses the system webview. Discovery and transfers work offline.

## Send a file

1. On the receiving PC, open **Device ID** and share the six-digit code with the sender through a trusted channel or in person.
2. On the sending PC, select **Send** beside the receiving device. Type the code or paste it to fill all six slots, then choose a file. Review the preview and select **Send file** to make the request.
3. On the receiving PC, review the request and choose a save location or decline it. AirMesh saves to a new filename. If the destination already exists, choose a different name.

Both copies need the six-digit-code build to transfer files. Earlier versions can still appear as **Discovery only**. A device code expires ten minutes after generation. Open **Device ID** to get a new one. **History** shows the last 200 completed transfers on this device, including both device names and the filename. AirMesh stores this history locally.

Both PCs show bytes transferred, average speed, and an estimated time remaining. Use **Cancel transfer** on either PC to stop an in-progress transfer. A canceled upload discards the partial file on the receiver. Update both PCs for cancellation confirmation across the network.

## Run from source

Use a current Node.js LTS and stable Rust. Windows builds use the MSVC toolchain and WebView2. Linux builds require the distribution's Tauri development libraries, including WebKitGTK, and an XDG desktop portal for file dialogs. [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)

```sh
npm ci
npm run tauri -- dev
```

To build a release executable on the target OS, run `npm run tauri -- build --no-bundle`. The executable is in `src-tauri/target/release/`. Running Vite alone previews the interface and displays a desktop-runtime message.

## Private Windows updates

The x64 Windows installer built by `scripts/release.ps1` checks the configured private GitHub repository after launch and every 30 minutes. It downloads only a newer release and verifies the installer with the bundled Tauri signing public key before running it. Windows closes AirMesh during installation. GitHub access is needed for updates. Local discovery works independently.

Each tester installs the signed NSIS installer once, installs [GitHub CLI](https://cli.github.com/), and signs in using `gh auth login --hostname github.com --web` with a GitHub account that has access to the private repo. Restart AirMesh after installing GitHub CLI so it can find `gh.exe` on PATH. The updater reads the session from GitHub CLI at runtime. The installer contains no GitHub credential.

### Publishing

Use one signing key for all releases in this update channel. On a Windows build machine, generate it once if it does not already exist.

```powershell
$keyFolder = Join-Path $env:LOCALAPPDATA 'AirMeshReleaseSigning'
New-Item -ItemType Directory -Force $keyFolder
npm run tauri -- signer generate --write-keys (Join-Path $keyFolder 'airmesh.key')
```

For GitHub Actions, set the private repo's Actions secret `TAURI_SIGNING_PRIVATE_KEY` to the private key contents, and the Actions variable `AIRMESH_UPDATER_PUBLIC_KEY` to the contents of `airmesh.key.pub`. If the key is password-protected, set the `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` secret as well. Run **Release AirMesh for Windows** from the Actions tab with a new version or push a version tag such as `v0.1.2`. GitHub builds and publishes the signed installer and update manifest to the same private repository. Keep the private key backed up outside Git.

To build locally with GitHub publishing permissions, run `./scripts/release.ps1 -Version 0.1.2 -Repository CoderZ90/p2p-light -Publish`. Omit `-Publish` to package and sign without uploading. Use a higher version for each published release. Existing portable `airmesh.exe` copies require the one-time installer migration.

## How discovery works

| Component | Responsibility |
| --- | --- |
| `src-tauri/src/identity.rs` | Creates a UUIDv4 on first launch in Tauri's per-user app-data directory. Atomic publication handles concurrent launches. A damaged identity file produces a visible error and remains available for recovery. |
| `discovery/protocol.rs` | Encodes and validates the versioned JSON beacon. Rejects malformed, oversized, incompatible and self-originated announcements. |
| `discovery/mod.rs` | Owns one UDP socket in a Tokio task, schedules heartbeats, receives datagrams and retries failed sockets after four seconds. |
| `discovery/registry.rs` | Tracks up to 256 peers by UUID, with the observed source IP and a local monotonic timestamp. Repeated announcements update the same row even when its IP changes. |
| Tauri and React | A read-only IPC command returns a consistent snapshot. The interface requests one every two seconds, after the previous request finishes. Packet handling stays independent of rendering. |

### Network decisions

Each instance sends a beacon immediately and every four seconds on UDP port `47731`. It joins IPv4 multicast group `239.255.77.31` on each eligible IPv4 adapter and also sends to each local subnet's broadcast address. The broadcast gives the same beacon a second path on networks that filter multicast. Both paths use a one-hop TTL and the registry combines announcements from the same device ID. A beacon carries the protocol name, version, device ID, display name and platform. The maximum accepted payload is 512 bytes.

The receiver derives a peer's address from the UDP datagram. Expiry uses time since local receipt, so machines can disagree about wall-clock time. A peer expires after 16 seconds without a heartbeat, on the next four-second sweep. The UI reflects the change on its next poll. This tolerates transient packet loss and handles abrupt shutdown without a goodbye message.

A socket failure clears the stale registry and starts a fresh session. AirMesh checks adapter addresses on each heartbeat and keeps working if at least one announcement path succeeds. **Listening** means the socket is ready and the OS accepted an outgoing announcement. It does not confirm that another device received it. Wi-Fi client isolation and host firewall policy can block both paths.

## Transfer protocol

Discovery announcements are visible on the LAN. The stable UUID and computer name are advertised in cleartext. Other participants can copy an ID or claim a name. Phase 2 adds an optional TCP port to the beacon. Each instance runs its own Axum HTTPS listener and selects an available port at launch.

The receiver generates an ephemeral TLS certificate and advertises its fingerprint with the transfer port. The sender pins the certificate in the TLS handshake. Before transferring file metadata, both sides prove they know the short device code using a SPAKE2 exchange tied to that certificate fingerprint. The receiver rate-limits pairing attempts. An incoming sender name is self-reported and shown as unverified.

An offer carries a filename and byte count. Receiver approval issues a single-use upload ticket. The client streams the file over HTTPS in bounded chunks. The receiver streams into a temporary file in the selected directory, checks the exact byte count, and publishes it without overwriting an existing file. Incomplete or rejected uploads leave no finished file. Each instance handles one incoming and one outgoing transfer at a time.

## Verification

```sh
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo test --locked --manifest-path src-tauri/Cargo.toml -- --ignored
```

The default tests cover concurrent first launch, identity corruption, discovery wire validation, registry capacity, address changes, heartbeat refresh, expiry, and filename validation. The opt-in network tests also cover multicast and broadcast discovery, certificate pinning, receiver consent, overwrite protection, and a streamed upload with byte-for-byte verification.

For a cross-machine check, use one Windows machine and one Linux machine on a multicast-capable LAN. Confirm both names appear, close one app, and allow up to 22 seconds for its row to disappear. Reopen it and expand **Device ID** to check persistence.

