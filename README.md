# PeopleMarket — Народный рынок

An open, decentralized marketplace protocol. Free listings, fair discovery, user-owned identities, optional independent payments and delivery.

Открытый протокол объявлений. Публикация, поиск и обычное общение бесплатны. Платное продвижение в органической выдаче запрещено. Официальные Telegram/MAX-боты и коммерческие приложения могут финансировать инфраструктуру прозрачной рекламой и дополнительными услугами.

**Status: R1C laboratory core: signed ingress, persistent SQLite FTS5 catalog, author-scoped deletion, and bounded loopback WebSocket snapshot and resumable page sync experiment, and verified two-copy local photo staging. Not a deployed marketplace.** No real payments, public relays, user data or production keys. See [media evidence](docs/R1C_MEDIA_EVIDENCE.md), [sync evidence](docs/R1B_SYNC_EVIDENCE.md), [R1B evidence](docs/R1B_EVIDENCE.md), [R1 architecture](docs/ARCHITECTURE_R1.md), [R0 architecture](docs/ARCHITECTURE.md), [roadmap](docs/ROADMAP.md), [security](SECURITY.md).

## Run locally

Requires stable Rust and Cargo.

```sh
cargo test --locked
cargo run --locked --example signed_listing
```

The example creates an ephemeral key and a synthetic listing. It does not publish to any relay.

## License

AGPL-3.0-only for this public core. Official commercial service integrations may be separate programs using the public protocol; the AGPL obligations still apply to covered code. No rights to a particular commercial brand are granted by this license.
