<div align="center">

# AirMesh
<p align="center">
    <img
        src="cover.png"
        alt="AirMesh — Offline P2P File Sharing"
        width="1200"
    />
</p>

**Share files nearby. No internet required.**

![Rust](https://img.shields.io/badge/Rust-1f2937?style=flat-square&logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri-1f2937?style=flat-square&logo=tauri&logoColor=24C8DB)
![React](https://img.shields.io/badge/React-1f2937?style=flat-square&logo=react&logoColor=61DAFB)
![TLS 1.3](https://img.shields.io/badge/TLS-1.3-238636?style=flat-square)

Local peer-to-peer file sharing for Windows, Linux, macOS and Android (test build).

[Features](#features) · [Getting started](#getting-started) · [How it works](#how-it-works) · [Development](#development)

</div>

---

AirMesh lets devices discover each other and exchange files directly over a local network. No cloud relay or active internet connection is required for discovery or transfers. Connect to the same Wi-Fi or LAN, choose a device, and send.

## Features

| | |
| :--- | :--- |
| **Automatic discovery**<br>Find nearby AirMesh devices without entering IP addresses. | **Offline transfers**<br>Send files over a shared local network, even without internet. |
| **Authenticated encryption**<br>TLS 1.3, certificate pinning and six-digit pairing via SPAKE2. | **Batch sharing**<br>Send up to 24 files, with three concurrent streams. |
| **Transfer controls**<br>Live progress, speed, estimated time remaining and cancellation. | **Local history**<br>Keep up to 200 completed transfers and reopen received file locations. |
| **Remembered devices**<br>Skip the pairing code on future sends in the approved direction. | **Safe file handling**<br>Receiver approval, overwrite protection and incomplete-file cleanup. |

## Getting started

### Supported platforms

| Platform | Package | Runtime |
| :--- | :--- | :--- |
| Windows | NSIS installer | WebView2 |
| Linux | Debian / AppImage | WebKitGTK 4.1, desktop portal, `xdg-open` |
| macOS | App / DMG | Built-in WKWebView |
| Android *(testing)* | ARM64 APK | Android 7.0+ with current System WebView |

Desktop test packages are available as artifacts from the **Desktop builds** GitHub Actions workflow. macOS test builds are unsigned and unnotarized. Repository access may be required.

### Send your first file

1. Open AirMesh on both devices connected to the same local network.
2. On the receiver, open **Device ID** and share the six-digit code through a trusted channel for first-time pairing.
3. On the sender, select **Send**, choose or drop files, review the queue and confirm.
4. On the receiver, approve the request and choose where to save the files.

Both devices can agree to remember a pairing. Future sends in that direction skip the code but still require receiver approval. Codes expire after ten minutes.

On Android, use **Choose files** to open the system picker. Received files stay in app storage until you use **Save a copy** in History. Allow local network access if prompted and keep both apps open during testing.

> **Note:** Devices must be reachable on the same LAN. Wi-Fi client isolation or firewalls may prevent discovery or connections. Multi-file batches require the newer build on both desktops; single-file sends remain compatible with the preceding encrypted build.

## How it works

<!-- readme-gen:start:architecture -->
```mermaid
sequenceDiagram
    participant S as Sender
    participant R as Receiver
    R-->>S: Local UDP discovery beacon
    S->>R: Pinned TLS 1.3 connection
    S->>R: Prove pairing credential
    R-->>S: Prove matching credential
    S->>R: Encrypted file offer
    R-->>S: Receiver approval and upload ticket
    loop Up to 3 concurrent file streams
        S->>R: Encrypted file data
        R-->>S: Save confirmation
    end
```
<!-- readme-gen:end:architecture -->

AirMesh uses **UDP multicast and subnet broadcast** for discovery, a **Rust / Tokio** backend for networking, and **Tauri IPC** to expose peer snapshots to the React interface. Files stream directly between devices over authenticated TLS 1.3 connections.

The packaged app embeds its interface, fonts and icons. Internet access may still be required to install missing runtimes or fetch updates.

### Security model

File names and contents are protected inside the authenticated connection. Discovery metadata (device names, addresses and certificate fingerprints) remains visible on the LAN, and traffic timing and volume may be observable. Verify the first pairing code directly with the intended receiver. Local keys, history and files rely on OS per-user storage protections.

## Development

Install a supported Node.js LTS release, stable Rust and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your operating system.

```sh
npm ci
npm run tauri -- dev
```

Build and bundle on the target operating system:

```sh
npm run tauri -- build -- --locked
```

Outputs are written to `src-tauri/target/release/`. Use `--no-bundle` for the executable alone. Vite alone previews the UI, not the native networking functionality.

<details>
<summary><strong>Build the Android test APK</strong></summary>

To build a test APK, set up Java, Android SDK platforms 36 and 37.0, the matching build tools, and NDK r28c using the [Tauri Android prerequisites](https://v2.tauri.app/start/prerequisites/#android). Then run:

```sh
rustup target add aarch64-linux-android
npm ci
npm run tauri -- android build --ci --debug --apk --target aarch64 -- --locked
```

Find the signed debug APK under `src-tauri/gen/android/app/build/outputs/apk/`.

</details>

## Testing

```sh
npm run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo test --locked --manifest-path src-tauri/Cargo.toml -- --ignored
```

The default suite covers identity, discovery, peer registry and filename validation. Opt-in network tests cover encrypted transfers, consent, cancellation, overwrite protection and pairing revocation.

<details>
<summary><strong>Test coverage and cross-device verification</strong></summary>

The default tests cover concurrent first launch, identity corruption, discovery wire validation, registry capacity, address changes, heartbeat refresh, expiry, and filename validation. The opt-in network tests also cover multicast and broadcast discovery, certificate pinning, receiver consent, overwrite protection, a streamed upload with byte-for-byte verification, parallel file admission and cancellation cleanup, batch delivery, and code-free sending after restart. They also check that a mismatched certificate and a revoked pairing fail closed.

For a cross-machine check, use two desktops, ideally with different operating systems on a multicast-capable LAN. Confirm both names appear, close one app, and allow up to 22 seconds for its row to disappear. Reopen it and expand **Device ID** to check persistence.

</details>

## Technical reference

<details>
<summary><strong>Discovery protocol and peer lifecycle</strong></summary>

| Component | Responsibility |
| --- | --- |
| `src-tauri/src/identity.rs` | Creates a UUIDv4 on first launch in Tauri's per-user app-data directory. Atomic publication handles concurrent launches. A damaged identity file produces a visible error and remains available for recovery. |
| `discovery/protocol.rs` | Encodes and validates the versioned JSON beacon. Rejects malformed, oversized, incompatible and self-originated announcements. |
| `discovery/mod.rs` | Owns one UDP socket in a Tokio task, schedules heartbeats, receives datagrams and retries failed sockets after four seconds. |
| `discovery/registry.rs` | Tracks up to 256 peers by UUID, with the observed source IP and a local monotonic timestamp. Repeated announcements update the same row even when its IP changes. |
| Tauri and React | A read-only IPC command returns a consistent snapshot. The interface requests one every two seconds, after the previous request finishes. Packet handling stays independent of rendering. |

#### Network decisions

Each instance sends a beacon immediately and every four seconds on UDP port `47731`. It joins IPv4 multicast group `239.255.77.31` on each eligible IPv4 adapter and also sends to each local subnet's broadcast address. The broadcast gives the same beacon a second path on networks that filter multicast. Both paths use a one-hop TTL and the registry combines announcements from the same device ID. A beacon carries the protocol name, version, device ID, display name and platform. The maximum accepted payload is 512 bytes.

The receiver derives a peer's address from the UDP datagram. Expiry uses time since local receipt, so machines can disagree about wall-clock time. A peer expires after 16 seconds without a heartbeat, on the next four-second sweep. The UI reflects the change on its next poll. This tolerates transient packet loss and handles abrupt shutdown without a goodbye message.

A socket failure clears the stale registry and starts a fresh session. AirMesh checks adapter addresses on each heartbeat and keeps working if at least one announcement path succeeds. **Listening** means the socket is ready and the OS accepted an outgoing announcement. It does not confirm that another device received it. Wi-Fi client isolation and host firewall policy can block both paths.

</details>

<details>
<summary><strong>Pairing, encryption and streaming internals</strong></summary>

The receiver keeps a TLS identity in its per-user AirMesh data directory. Discovery advertises its certificate fingerprint and transfer port. The first send pins the presented certificate and uses the six-digit code in a SPAKE2 exchange bound to that fingerprint. AirMesh limits a code to twelve handshake attempts and a ten-minute lifetime. Open **Device ID** for a fresh code after it expires or reaches its attempt limit.

If both sides choose to remember the pairing, AirMesh derives a separate high-entropy credential from that first exchange and saves it locally. On later sends, the app checks the stored fingerprint and proves possession of the saved credential. It uses TLS 1.3 for offers and files, and the receiver still approves each send. A changed fingerprint blocks the send. Use **Paired devices** to forget a pairing, even while the other PC is offline.

An offer carries filenames and byte counts. The sender reads each active file in 64 KiB chunks. The receiver streams to temporary files in the approved destination folder, checks the exact byte counts, and commits each file without overwriting anything. Each instance handles one incoming batch and one outgoing batch at a time. The interface loads only the selected file preview.

#### Security boundaries

Discovery still reveals device names, addresses, and fingerprints to nearby systems. LAN observers may also see when devices communicate and how much traffic they exchange. File names and contents travel inside the authenticated TLS connection. A first-time sender name is self-reported. Verify the first code with the intended receiver directly or share it through a trusted channel.

Saved pairings, device keys, transfer history, and completed files rely on the operating system’s per-user storage protections. A compromised endpoint can access files already present there. GitHub updater packages use a separate release signing key and Tauri verifies the signature before installing an update.

</details>

<details>
<summary><strong>Private Windows updates and release signing</strong></summary>

The x64 Windows installer built by `scripts/release.ps1` checks the configured private GitHub repository after launch and every 30 minutes. It downloads only a newer release and verifies the installer with the bundled Tauri signing public key before running it. Windows closes AirMesh during installation. GitHub access is needed for updates. Local discovery works independently.

Each tester installs the signed NSIS installer once, installs [GitHub CLI](https://cli.github.com/), and signs in using `gh auth login --hostname github.com --web` with a GitHub account that has access to the private repo. Restart AirMesh after installing GitHub CLI so it can find `gh.exe` on PATH. The updater reads the session from GitHub CLI at runtime. The installer contains no GitHub credential.

#### Publishing

Use one signing key for all releases in this update channel. On a Windows build machine, generate it once if it does not already exist.

```powershell
$keyFolder = Join-Path $env:LOCALAPPDATA 'AirMeshReleaseSigning'
New-Item -ItemType Directory -Force $keyFolder
npm run tauri -- signer generate --write-keys (Join-Path $keyFolder 'airmesh.key')
```

For GitHub Actions, set the private repo's Actions secret `TAURI_SIGNING_PRIVATE_KEY` to the private key contents, and the Actions variable `AIRMESH_UPDATER_PUBLIC_KEY` to the contents of `airmesh.key.pub`. If the key is password-protected, set the `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` secret as well. Run **Release AirMesh for Windows** from the Actions tab with a new version or push a version tag such as `v0.1.2`. GitHub builds and publishes the signed installer and update manifest to the same private repository. Keep the private key backed up outside Git.

To build locally with GitHub publishing permissions, run `./scripts/release.ps1 -Version 0.1.2 -Repository CoderZ90/p2p-light -Publish`. Omit `-Publish` to package and sign without uploading. Use a higher version for each published release. Existing portable `airmesh.exe` copies require the one-time installer migration.

</details>

---

<div align="center">
    
**Disclaimer:**
Lol this was my first time coding something with AI and it was fun though learned a lot of things (didnt vibecode it XD.. learned everything on the way because i like knowing how computers work and trying different things)

**And Yes AI was used in the development of this project ( :D well i had tokens left so why not its just a side project made for myself but feel free to contribute and star the repo if you liked it.**

</div>
