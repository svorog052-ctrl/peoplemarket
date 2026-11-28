# PeopleMarket — Народный рынок

An open, decentralized marketplace protocol. Free listings, fair discovery, user-owned identities, optional independent payments and delivery.

Открытый протокол объявлений. Публикация, поиск и обычное общение бесплатны. Платное продвижение в органической выдаче запрещено. Официальные Telegram/MAX-боты и коммерческие приложения могут финансировать инфраструктуру прозрачной рекламой и дополнительными услугами.

**Status: R2B laboratory core: signed ingress, persistent SQLite FTS5 catalog, author-scoped deletion, and bounded loopback WebSocket snapshot and resumable page sync experiment, verified two-copy local photo staging, signed media references, a read-only web demo, and an interactive local seller lab with optional persistent identity and catalog recovery. Not a deployed marketplace.** No real payments, public relays, user data or production keys. See [persistent lab evidence](docs/R2B_PERSISTENT_LAB.md), [seller evidence](docs/R2A_SELLER_EVIDENCE.md), [web evidence](docs/R1C_WEB_EVIDENCE.md), [media evidence](docs/R1C_MEDIA_EVIDENCE.md), [sync evidence](docs/R1B_SYNC_EVIDENCE.md), [R1B evidence](docs/R1B_EVIDENCE.md), [R1 architecture](docs/ARCHITECTURE_R1.md), [R0 architecture](docs/ARCHITECTURE.md), [roadmap](docs/ROADMAP.md), [security](SECURITY.md).

## Run locally

Requires stable Rust and Cargo.

```sh
cargo test --locked
cargo run --locked --example signed_listing
```

The example creates an ephemeral key and a synthetic listing. It does not publish to any relay.

### Local web demo

```sh
cargo run --locked --example web_catalog -- 8787
```

Open http://127.0.0.1:8787/ on the same computer. Six synthetic listings, no real sales. Loopback-only, read-only; exits after 30 minutes idle. In a separate terminal, test with `python3 scripts/smoke_web.py 8787` (Windows: `py -3 -X utf8 scripts/smoke_web.py 8787`). Do not expose this laboratory server to the internet.

### Interactive seller lab

```sh
cargo run --locked --example seller_catalog -- 8788
```

Open http://127.0.0.1:8788/seller on the same computer. Create a temporary test account; publish, edit, upload one test photo, mark sold, delete. No production identity or permanent key storage. Only synthetic data; never expose to the internet. Windows launcher: `powershell -NoProfile -File scripts/start_seller_lab.ps1`. Rebuilding with a running Windows example can lock its executable; the launcher runs a separate copy.

### Persistent private lab

```sh
cargo run --locked --example seller_catalog -- 8789 --persistent
```

Open http://127.0.0.1:8789/seller. Save the newly issued test recovery key securely; it is not saved by the application. The catalog and photo data are stored under target/persistent-lab in the working directory. No real accounts or public deployment. See the R2B evidence for limitations.

## License

AGPL-3.0-only for this public core. Official commercial service integrations may be separate programs using the public protocol; the AGPL obligations still apply to covered code. No rights to a particular commercial brand are granted by this license.
