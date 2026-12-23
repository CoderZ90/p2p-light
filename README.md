<div align="center">

<img src="./cover.png" alt="cover-image" width="100%" />

#

<br />

<p align="center">
    <img
        src="src-tauri/icons/mark.svg"
        alt="Airpeer — Offline P2P File Sharing"
        width="96"
    />
</p>

# Airpeer

**Share files nearby. No internet required.**

![Rust](https://img.shields.io/badge/Rust-1f2937?style=flat-square&logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri-1f2937?style=flat-square&logo=tauri&logoColor=24C8DB)
![React](https://img.shields.io/badge/React-1f2937?style=flat-square&logo=react&logoColor=61DAFB)
![TLS 1.3](https://img.shields.io/badge/TLS-1.3-238636?style=flat-square)

Local peer-to-peer file sharing for Windows, Linux, macOS and Android (test build).

[Features](#features) · [Getting started](#getting-started) · [How it works](#how-it-works) · [Development](#development) · [Technical reference](#technical-reference)

</div>

---

Airpeer is a small file-sharing app I started building because I wanted to move files between my devices without uploading them somewhere first. The idea is simple: open the app on two devices, connect them to the same local network, pick a file and send it.

There is no account to create or central server to set up. Each device runs its own networking service, discovers other Airpeer instances and transfers files directly to them. Discovery and file transfers work even when the network has no internet access.

Under the hood, the native backend is written in Rust with Tokio, while the interface is built with React and TypeScript using Tauri. I wanted to understand how device discovery, authentication and file streaming actually work rather than just build a UI around an existing file-sharing service.

## Features

|                                                                                                   |                                                                                                  |
| :------------------------------------------------------------------------------------------------ | :----------------------------------------------------------------------------------------------- |
| **Automatic discovery**<br>Find nearby Airpeer devices without entering IP addresses.             | **Offline transfers**<br>Send files over a shared local network, even without internet.          |
| **Authenticated encryption**<br>TLS 1.3, certificate pinning and six-digit pairing via SPAKE2.    | **Batch sharing**<br>Send up to 24 files, with three concurrent streams.                         |
| **Transfer controls**<br>Live progress, speed, estimated time remaining and cancellation.         | **Local history**<br>Keep up to 200 completed transfers and reopen received file locations.      |
| **Remembered devices**<br>Skip the pairing code on future sends in the approved direction.        | **Safe file handling**<br>Receiver approval, overwrite protection and incomplete-file cleanup.   |
| **Direct transfers**<br>Files go straight from the sender to the receiver, without a cloud relay. | **Persistent identity**<br>Devices keep the same ID across restarts and network address changes. |
| **Streamed uploads**<br>Files are read in chunks instead of loading the entire file into memory.  | **Signed Windows updates**<br>The installed app verifies update signatures before installation.  |

## Getting started

### Supported platforms

| Platform            | Package           | Runtime                                   |
| :------------------ | :---------------- | :---------------------------------------- |
| Windows             | NSIS installer    | WebView2                                  |
| Linux               | Debian / AppImage | WebKitGTK 4.1, desktop portal, `xdg-open` |
| macOS               | App / DMG         | Built-in WKWebView                        |
| Android _(testing)_ | ARM64 APK         | Android 7.0+ with current System WebView  |

Download [release builds](https://github.com/CoderZ90/p2p-light/releases) or read the [Airpeer 0.1.25 release notes](docs/release-notes/0.1.25.md). Desktop test packages are available from the **Desktop builds** GitHub Actions workflow. macOS builds are unsigned and unnotarized. Repository access may be required.

In **Nearby devices**, a phone, laptop, or monitor icon helps you identify the receiver. A monitor also appears when a peer does not report its hardware form factor. Device names start with a capital letter in this view.

### Send your first file

1. Open Airpeer on both devices connected to the same local network.
2. On the receiver, open **Device ID** and share the six-digit code through a trusted channel for first-time pairing.
3. On the sender, select **Send**, choose or drop files, review the queue and confirm.
4. On the receiver, approve the request and choose where to save the files.

Both devices can agree to remember a pairing. Future sends in that direction skip the code but still require receiver approval. Codes expire after ten minutes.

On Android, use **Choose files** to open the system picker. Received files stay in app storage until you use **Save a copy** in History. Allow local network access if prompted and keep both apps open during testing.

You can also share files from another Android app. Choose **Share → Airpeer**, select the receiving device in Airpeer, then choose **Use shared files** in the send dialog. Review the selection before sending.

Android 0.1.12 and later check the release feed when you return after leaving the app. If a newer Android build is available, choose **Install update** or **Later**. Airpeer verifies the APK checksum, package ID, version, and signing certificate before opening the Android installer. On Android 8 or later, the first update may ask you to allow installs from Airpeer. Return to the app and tap **Install update** again after granting access. Devices running 0.1.11 or earlier need a one-time manual installation of the newer APK.

Automatic discovery works on a shared LAN. Wi-Fi client isolation and firewalls can prevent connections. Multi-file batches require a batch-capable build on both devices.

### Connect by IP over Ethernet, Wi-Fi, USB tethering, or a VPN

Open **Direct connection** on the sender, enter the receiver’s IPv4 or IPv6 address, and choose **Continue to send**. On the receiver, use **Show my addresses and link** to find the IP for the Ethernet, USB, Wi-Fi, or VPN adapter. After plugging in a cable, use **Refresh addresses** to rescan. For a QR code on Android, choose **Scan QR code → Scan with camera**, then take a photo of the receiver’s code. Use **Choose QR image** to read a saved screenshot.

For a wired transfer, connect both devices to the same Ethernet switch or router, connect two computers directly by Ethernet, or enable USB tethering on your Android phone while it is connected to the computer. With a direct Ethernet cable and no DHCP server, use the devices’ automatic IPv4 addresses if both start with 169.254. You can also assign 192.168.50.1 and 192.168.50.2 with subnet mask 255.255.255.0 on the Ethernet adapters if that subnet is free. A gateway is unnecessary on that link.

Manual IP lookup requires this feature on both devices and TCP port 47732 on the receiver. Files use the separately advertised TCP transfer port. If lookup is blocked or the receiver runs a link-only version, share its connection link through a trusted channel and paste it into the same field.

Airpeer 0.1.25 restores the Linux direct-IP listener immediately after a restart, even while earlier connections are closing.

The link includes the receiver’s address, current TCP port, device ID, and certificate fingerprint. First-time pairing still requires the receiver’s six-digit code, and the receiver still approves incoming files. Get a fresh link after restarting the receiver or changing its VPN address.

The VPN must route TCP from the sender to the receiver on the port shown in the link. This works with peer routes such as Tailscale, WireGuard, or Cloudflare Mesh. An outbound proxy or exit-only VPN alone does not provide that route. Airpeer follows the system routing table and contacts only the peer you select.

## How it works

There are two separate parts to Airpeer's networking: finding other devices and actually sending files. Discovery uses UDP because it can announce a device to several machines at once. Transfers use HTTPS because they need a reliable, encrypted connection between two specific devices.

### 1. The architecture

```mermaid
flowchart LR
    subgraph A[Device A]
        direction TB
        AU[React interface] <-->|Tauri IPC| AR[Rust / Tokio]
        AR --- AD[UDP discovery]
        AR --- AT[HTTPS client and server]
    end
    subgraph B[Device B]
        direction TB
        BU[React interface] <-->|Tauri IPC| BR[Rust / Tokio]
        BR --- BD[UDP discovery]
        BR --- BT[HTTPS client and server]
    end
    AD <-->|Local beacons| BD
    AT <-->|TLS 1.3 / TCP| BT
```

Both devices run the same app. There is no dedicated server machine: an Airpeer instance can act as a sender or receiver. The React interface handles file selection, device lists and transfer controls; Rust handles sockets, pairing, disk access and the actual transfer. Tauri IPC connects the two layers.

### 2. Finding nearby devices

On first launch, Airpeer creates a UUIDv4 and stores it in the app-data directory. This ID stays the same even if the device gets a different IP address later. Each instance also has a local TLS identity and runs an HTTPS transfer server on a dynamically assigned port.

The discovery task sends small JSON announcements over UDP every four seconds. It uses both IPv4 multicast and subnet broadcast, so discovery has a second path when a network filters multicast.

```mermaid
flowchart TD
    A[Airpeer starts] --> B[Load persistent device identity]
    B --> C[Open UDP socket on port 47731]
    C --> D[Send discovery beacon]
    D --> E[Multicast: 239.255.77.31]
    D --> F[Local subnet broadcast]
    E --> G[Nearby Airpeer instance]
    F --> G
    G --> H[Validate beacon and update peer registry]
    H --> I[React reads snapshot through Tauri IPC]
    I --> J[Device appears in the list]
```

An announcement contains the device identity, display name, platform, protocol version and information needed to establish the transfer connection, including its certificate fingerprint and transfer port. Laptop peers can advertise their form factor with the optional `is_laptop` field. The source IP comes from the received datagram.

| Discovery setting      | Value                                   |
| :--------------------- | :-------------------------------------- |
| UDP port               | `47731`                                 |
| IPv4 multicast group   | `239.255.77.31`                         |
| Announcement interval  | 4 seconds                               |
| Peer expiry            | 16 seconds, checked on a 4-second sweep |
| Maximum beacon size    | 512 bytes                               |
| Peer registry capacity | 256                                     |
| UI snapshot interval   | 2 seconds                               |

The registry is keyed by device ID, so multicast and broadcast announcements do not create duplicate rows. If a laptop disconnects or closes the app, its entry eventually expires without needing an explicit goodbye packet.

### 3. Pairing two devices

Finding a device on the LAN does not mean it can be trusted. Before the first transfer, the sender needs the receiver's six-digit pairing code. Share that code directly with the intended sender or through a trusted channel.

Airpeer uses SPAKE2, a password-authenticated key exchange, to establish a shared secret without sending the code itself as a plaintext password. The exchange is bound to the receiver's TLS certificate fingerprint, and both sides confirm the matching credential. Codes last ten minutes and allow up to twelve handshake attempts.

```mermaid
sequenceDiagram
    participant S as Sender
    participant R as Receiver
    R-->>S: Discovery beacon with certificate fingerprint
    Note over S,R: Share six-digit code through a trusted channel
    S->>R: TLS 1.3 connection with certificate pinning
    S->>R: SPAKE2 pairing message
    R-->>S: SPAKE2 response
    Note over S,R: Derive shared secret and confirm credentials
    S->>R: Credential confirmation
    R-->>S: Matching confirmation
    opt Both devices agree to remember the pairing
        Note over S,R: Store a separate derived pairing credential locally
    end
```

For remembered devices, later sends use the saved high-entropy credential instead of asking for another six-digit code. A changed certificate fingerprint blocks the send. Remembering a device is not permission to write files automatically; the receiver still approves every transfer. Pairings can be revoked from **Settings → Paired devices**.

### 4. Sending and receiving files

Once the connection is authenticated, the sender submits an offer with the filenames and sizes. The receiver can decline or approve the offer and choose a destination. An approved offer returns an upload ticket used for the file streams.

<!-- readme-gen:start:architecture -->

```mermaid
sequenceDiagram
    participant S as Sender
    participant R as Receiver
    participant D as Receiver disk
    S->>R: Authenticated file offer
    R->>R: Show incoming request
    alt Receiver declines
        R-->>S: Reject offer
    else Receiver approves
        R-->>S: Upload ticket
        loop Up to 3 concurrent file streams
            S->>R: Stream file chunks over TLS
            R->>D: Write temporary file
            R->>R: Check received byte count
            R->>D: Commit without overwriting
            R-->>S: Save confirmation
        end
    end
```

<!-- readme-gen:end:architecture -->

The sender reads active files in 64 KiB chunks. The receiver writes the incoming stream to temporary files instead of buffering the whole upload in memory. Once the expected byte count matches, the file is committed without overwriting an existing file. Cancellation and failed uploads are handled with incomplete-file cleanup.

| Transfer setting            | Value                                             |
| :-------------------------- | :------------------------------------------------ |
| Files per batch             | Up to 24                                          |
| Concurrent file streams     | Up to 3                                           |
| Sender read chunk           | 64 KiB                                            |
| Configured per-file limit   | 1 TiB (not a tested throughput or size guarantee) |
| Active batches per instance | One incoming and one outgoing                     |
| Completed history           | Up to 200 entries                                 |

The interface displays transfer progress, speed and estimated time remaining. Completed transfers appear in local history, where received file locations can be reopened. Android keeps received files in app storage until a copy is exported through History.

On desktop, select **Remember the folder I choose** when approving a transfer. Later, select **Accept and save here** to use that folder, **Choose another location** for this transfer, or **Forget saved folder** to clear the preference. Each incoming transfer still requires your approval.

In desktop History, use **Send again** on a sent file or **Send batch again** on a batch. When the original recipient is online, Airpeer queues the available original files for your review. Files sent before this feature was added do not have enough information to reopen the original draft.

### 5. Why it works without internet

```mermaid
flowchart LR
    A[Sender] <-->|Local Wi-Fi or Ethernet| N[Local network]
    N <-->|Local Wi-Fi or Ethernet| B[Receiver]
    N -.- I[Internet not required]
```

A router or hotspot can connect two devices locally even when it has no internet access. Airpeer sends its discovery packets and file data over that local connection. It does not upload the files to a remote server or depend on a cloud service to locate the receiver.

| Network setup                            | Expected behavior                                  |
| :--------------------------------------- | :------------------------------------------------- |
| Same Wi-Fi, with or without internet     | Supported if peers can reach each other            |
| Shared Ethernet LAN                      | Supported                                          |
| Mobile hotspot with mobile data disabled | Possible if the hotspot permits peer communication |
| Separate remote networks                 | Not supported by the current LAN protocol          |
| Bluetooth only / no local network        | Not supported                                      |

Airpeer is not a multi-hop mesh network or a Wi-Fi Direct implementation. A working network path between the devices is still required. Guest Wi-Fi, client isolation and firewalls can block discovery or transfers.

The packaged app embeds its interface, fonts and icons. Internet access may still be needed to install runtimes, download the app or fetch updates.

### Security model

TLS 1.3 protects file names and contents in transit, while certificate pinning and pairing help authenticate the connection. Discovery packets are not encrypted: device names, addresses and fingerprints remain visible to nearby systems. Traffic timing and volume may also be observable.

The pairing code must be verified with the intended receiver. Local keys, saved pairings, history and files rely on OS per-user storage protections. Airpeer cannot protect files against an already compromised endpoint. This is a side project, not an independently audited security product.

## Development

Install Bun, Node.js 24 LTS, stable Rust and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your operating system.

```sh
bun install --frozen-lockfile
bun run tauri dev
```

Build and bundle on the target operating system:

```sh
bun run tauri build -- --locked
```

Outputs are written to `src-tauri/target/release/`. Use `--no-bundle` for the executable alone. Vite alone previews the UI, not the native networking functionality.

<details>
<summary><strong>Build the Android test APK</strong></summary>

To build a test APK, set up Java, Android SDK platforms 36 and 37.0, the matching build tools, and NDK r28c using the [Tauri Android prerequisites](https://v2.tauri.app/start/prerequisites/#android). Then run:

```sh
rustup target add aarch64-linux-android
bun install --frozen-lockfile
bun run tauri android build --ci --debug --apk --target aarch64 -- --locked
```

Find the signed debug APK under `src-tauri/gen/android/app/build/outputs/apk/`.

</details>

## Testing

```sh
bun run build
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo test --locked --manifest-path src-tauri/Cargo.toml -- --ignored
```

The default suite covers identity, discovery, peer registry and filename validation. Opt-in network tests cover encrypted transfers, consent, cancellation, overwrite protection, pairing revocation, and immediate TCP listener restart on Linux.

<details>
<summary><strong>Test coverage and cross-device verification</strong></summary>

The default tests cover concurrent first launch, identity corruption, discovery wire validation, registry capacity, address changes, heartbeat refresh, expiry, and filename validation. The opt-in network tests also cover multicast and broadcast discovery, certificate pinning, receiver consent, overwrite protection, a streamed upload with byte-for-byte verification, parallel file admission and cancellation cleanup, batch delivery, and code-free sending after restart. They also check that a mismatched certificate and a revoked pairing fail closed.

For a cross-machine check, use two desktops, ideally with different operating systems on a multicast-capable LAN. Confirm both names appear, close one app, and allow up to 22 seconds for its row to disappear. Reopen it and expand **Device ID** to check persistence.

</details>

## Technical reference

The following sections are for anyone who wants to dig into the implementation or contribute.

<details>
<summary><strong>Transfer API and source layout</strong></summary>

Each instance exposes an internal HTTPS API through Axum. These routes are part of the peer protocol, not a public cloud API.

| Method | Route                         | Purpose                    |
| :----- | :---------------------------- | :------------------------- |
| POST   | `/v2/pair`                    | Pairing exchange           |
| POST   | `/v2/offer`                   | Submit a file offer        |
| DELETE | `/v2/offer/{challenge}`       | Cancel an offer            |
| PUT    | `/v2/upload/{ticket}`         | Single-file upload         |
| PUT    | `/v2/upload/{ticket}/{index}` | Batch item upload          |
| GET    | Upload routes                 | Retrieve transfer receipts |

| Source                           | Responsibility                                    |
| :------------------------------- | :------------------------------------------------ |
| `src/main.tsx`                   | React interface and native command invocation     |
| `src-tauri/src/identity.rs`      | Persistent device ID                              |
| `src-tauri/src/discovery/`       | Discovery protocol, socket task and peer registry |
| `src-tauri/src/transfer/mod.rs`  | Transfer service and routing                      |
| `src-tauri/src/transfer/pair.rs` | Pairing and credential exchange                   |
| `src-tauri/src/transfer/tls.rs`  | TLS identity and certificate pinning              |
| `scripts/release.ps1`            | Local signed release builds                       |

</details>

<details>
<summary><strong>Discovery protocol and peer lifecycle</strong></summary>

| Component                   | Responsibility                                                                                                                                                                                                |
| --------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `src-tauri/src/identity.rs` | Creates a UUIDv4 on first launch in Tauri's per-user app-data directory. Atomic publication handles concurrent launches. A damaged identity file produces a visible error and remains available for recovery. |
| `discovery/protocol.rs`     | Encodes and validates the versioned JSON beacon. Rejects malformed, oversized, incompatible and self-originated announcements.                                                                                |
| `discovery/mod.rs`          | Owns one UDP socket in a Tokio task, schedules heartbeats, receives datagrams and retries failed sockets after four seconds.                                                                                  |
| `discovery/registry.rs`     | Tracks up to 256 peers by UUID, with the observed source IP and a local monotonic timestamp. Repeated announcements update the same row even when its IP changes.                                             |
| Tauri and React             | A read-only IPC command returns a consistent snapshot. The interface requests one every two seconds, after the previous request finishes. Packet handling stays independent of rendering.                     |

#### Network decisions

Each instance sends a beacon immediately and every four seconds on UDP port `47731`. It joins IPv4 multicast group `239.255.77.31` on each eligible IPv4 adapter and also sends to each local subnet's broadcast address. The broadcast gives the same beacon a second path on networks that filter multicast. Both paths use a one-hop TTL and the registry combines announcements from the same device ID. A beacon carries the protocol name, version, device ID, display name and platform. The maximum accepted payload is 512 bytes.

The receiver derives a peer's address from the UDP datagram. Expiry uses time since local receipt, so machines can disagree about wall-clock time. A peer expires after 16 seconds without a heartbeat, on the next four-second sweep. The UI reflects the change on its next poll. This tolerates transient packet loss and handles abrupt shutdown without a goodbye message.

A socket failure clears the stale registry and starts a fresh session. Airpeer checks adapter addresses on each heartbeat and keeps working if at least one announcement path succeeds. **Listening** means the socket is ready and the OS accepted an outgoing announcement. It does not confirm that another device received it. Wi-Fi client isolation and host firewall policy can block both paths.

</details>

<details>
<summary><strong>Pairing, encryption and streaming internals</strong></summary>

The receiver keeps a TLS identity in its per-user Airpeer data directory. Discovery advertises its certificate fingerprint and transfer port. The first send pins the presented certificate and uses the six-digit code in a SPAKE2 exchange bound to that fingerprint. Airpeer limits a code to twelve handshake attempts and a ten-minute lifetime. Open **Device ID** for a fresh code after it expires or reaches its attempt limit.

If both sides choose to remember the pairing, Airpeer derives a separate high-entropy credential from that first exchange and saves it locally. On later sends, the app checks the stored fingerprint and proves possession of the saved credential. It uses TLS 1.3 for offers and files, and the receiver still approves each send. A changed fingerprint blocks the send. Use **Settings → Paired devices** to forget a pairing, even while the other PC is offline.

An offer carries filenames and byte counts. The sender reads each active file in 64 KiB chunks. The receiver streams to temporary files in the approved destination folder, checks the exact byte counts, and commits each file without overwriting anything. Each instance handles one incoming batch and one outgoing batch at a time. The interface loads only the selected file preview.

#### Security boundaries

Discovery still reveals device names, addresses, and fingerprints to nearby systems. LAN observers may also see when devices communicate and how much traffic they exchange. File names and contents travel inside the authenticated TLS connection. A first-time sender name is self-reported. Verify the first code with the intended receiver directly or share it through a trusted channel.

Saved pairings, device keys, transfer history, and completed files rely on the operating system’s per-user storage protections. A compromised endpoint can access files already present there. GitHub updater packages use a separate release signing key and Tauri verifies the signature before installing an update.

</details>

<details>
<summary><strong>Signed Windows updates</strong></summary>

Install the signed x64 Windows setup package once. When you close the app, Airpeer checks once for a newer Windows release. With no update or an unreachable feed, it closes normally. If a newer version exists, choose **Close and update** to download and verify it, or **Skip and close**. Escape cancels closing. Closing during a transfer skips the check.

The Windows release workflow publishes a signed NSIS installer and a Tauri-compatible `latest.json` on app-code pushes to `main`. Add public release notes in `docs/release-notes/<version>.md` before publishing. Website-only changes do not trigger a release. Automatic downloads require the GitHub Releases feed to be publicly readable. Portable and older private-channel builds need a one-time installation of the new setup package.

Configure the Actions secret `TAURI_SIGNING_PRIVATE_KEY` and variable `AIRMESH_UPDATER_PUBLIC_KEY` from the existing signing pair. A protected key also requires the secret `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Keep the private key outside the repository. To build a signed installer locally, run `./scripts/release.ps1 -Version 0.1.7 -Repository CoderZ90/p2p-light`. The script also accepts the existing key pair in the local AirMeshReleaseSigning folder. The updater public key and release signatures can be published; the signing private key and its password must stay secret.

</details>

## Contributing

If you run into a discovery or transfer issue, open an issue with your OS, app version, network setup and steps to reproduce it. Please remove pairing codes, private keys and personal file paths from any logs you share.

PRs are welcome, especially for cross-platform testing, networking edge cases and bug fixes.

---

<div align="center">

**A little note from me**

This was my first time building a project with AI helping me along the way, and it was honestly pretty fun :D and Yes it isnt made to replace any product or softwares i made it during weekends in my free time.

I used it while working through the networking and Rust parts, but I also wanted to understand what was happening underneath instead of just getting something that worked. I ended up learning a lot about UDP, TLS, pairing and how files actually move between computers.Yes, AI was used in developing Airpeer. This started as a small side project for myself, but feel free to try it, contribute, or leave a star if you like it!

</div>
