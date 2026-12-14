I want to build a lightweight, cross-platform, local-first peer-to-peer file-sharing desktop application inspired by LocalSend.

This project will eventually serve as a foundation for a decentralized local networking ecosystem called Airpeer.

Tech stack:

- Tauri
- Rust
- React and TypeScript
- Tailwind CSS and shadcn/ui
- Tokio
- Axum

Architecture requirements:

- No centralized server.
- No accounts or cloud dependencies.
- No internet connection required.
- Automatic peer discovery using UDP multicast.
- Direct file transfers using HTTP streaming over TCP.
- Low memory consumption.
- Modular, maintainable architecture.
- Support Windows and Linux initially.
- Design for authenticated and encrypted communication.

For now, implement only Phase 1:

1. Initialize the project.
2. Create a modular Rust networking engine.
3. Generate a persistent local device ID.
4. Implement automatic device discovery.
5. Maintain a registry of discovered peers with heartbeat and expiry mechanisms.
6. Expose discovered devices to the Tauri frontend.
7. Create a minimal, modern device discovery interface.

Do not implement file transfers yet.

Explain the architecture and important networking decisions. Avoid unnecessary abstractions, dependencies and overengineering. Include appropriate error handling and tests.

The objective is not just to create a working application, but to establish a reliable networking foundation that can later support file transfers, messaging and decentralized peer-to-peer communication.
