# Fugo Coordination Service

A lightweight, self-hostable rendezvous service for Fugo Launcher's numeric invite codes and P2P NAT traversal candidate exchange.

- **Metadata only**: It exchanges connection candidates (`ipv6_direct`, `upnp_ipv4`, `p2p_udp`, `tunneler`, `lan_ipv4`), server metadata, and optional join approvals. It **does not relay Minecraft traffic**.
- **6-digit join locators**: Codes (`482-915`) are short-lived join locators (default TTL 30 minutes, bounded 1–120 minutes), not security credentials.
- **Abuse resistance**: Per-IP rate limits, failed-lookup throttling, bounded payload sizes (`32 KiB`), collision-checked code allocation, and separate bearer `host_token` authorization for heartbeats, approvals, and closure.

## Run locally

```sh
FUGO_COORD_BIND=0.0.0.0:8787 cargo run --release --manifest-path coordination-service/Cargo.toml
```

## Run tests

```sh
cargo test --manifest-path coordination-service/Cargo.toml
```
