# PeopleMarket architecture — R0 / 2026-11-28

## Principles
Free publication/search/chat; no paid organic ranking, mandatory sales commission, mining, token or wallet. Portable identities and open protocol, independent operators. The founder owns the official bot accounts, commercial brand and separate commercial services; other clients can use the protocol. Ads clearly labeled and separate from organic listings. Trademark availability and governance are not yet established.

## Data path
1. Rust core builds and verifies Nostr NIP-01 signed NIP-99 kind 30402 events. Identity is a key; listing identity is (public key, kind, d tag). NIP-09 deletion requests and sold status: clients should honor them, but remote deletion cannot be guaranteed. Never publish personal delivery addresses, banking data, private chats or credentials.
2. Multiple independently administered Nostr relays via WSS; no compulsory relay, regional/category subscriptions, deduplication and deterministic revision selection. Nostr is not itself a blockchain or direct peer-to-peer transport.
3. Blossom HTTP media endpoints, SHA-256 integrity verification, stripped EXIF, bounded images and thumbnail generation. Explicit multi-host uploads, availability checks, expiry and moderation. Optional IPFS later; no implied automatic persistence.
4. SQLite + FTS5 local indexes; rank by chosen filters, relevance and transparent rotation for comparable offers. No paid visibility boost.
5. Native node transport experiment with libp2p/QUIC, relay fallback and NAT traversal. WebSocket/WebRTC for browser connectivity. Compare to simpler relay-only baseline.
6. Optional chain anchoring of batched public event commitments. Solana Alpenglow first benchmark candidate, Sui alternate; no NFT or mandatory on-chain listing write. Compare end-to-end p50/p95/p99 and fees, not advertised TPS. Anchor only if it adds verifiable value; a hash does not prove a listing is truthful or available.
7. Mobile Flutter clients Android/iOS with Rust bindings; opt-in quotas, Wi-Fi-only, charging-only, stop on low battery, bounded cache. iOS/Android background work is constrained. Independent always-on relays remain essential. No untrusted file redistribution by default.
8. Browser, Windows/Linux/macOS and founder-owned Telegram/MAX interfaces, using the same open protocol. Bot-side accounts/keys need explicit secure custodial design, export and migration; private user identities never in public source.

## Trade and safety
Meet-up cash, independent bank transfer/SBP and barter first. No claim of escrow for direct transfers. Later regulated payment providers reserve/release/return funds, signed provider receipts where possible. No private payment data on public network; crypto payments only where legal; no mandatory cryptocurrency. Delivery adapters for CDEK, Russian Post, Yandex Delivery, large cargo and private carriers subject to contracts; compare real quotes, optional insurance/return/dispute path. Carrier receipt does not prove contents. Platform does not custody customer funds. Partner revenue disclosed and not used for organic ranking.
Reputation: signed transaction-linked reviews, provider verification distinguished from self-attested trades, anti-Sybil analysis, fraud reports, appeals, local moderation and operator policies. Signatures prove key control, not real identity or honest conduct. No public accusations or sensitive identity evidence by default.
Funding: clearly separated ads, optional pro services, disclosed referral income, donations. Free access independent of participation; resource costs are real. No sale of personal data. Country-specific legal/privacy/consumer obligations and provider contracts must be reviewed before launch.

## Acceptance targets (not measurements)
Warm local search p95 <= 200 ms; cached catalog p95 <= 500 ms; warm thumbnail p95 <= 500 ms; listing publish to available relays p95 <= 2 s. Define hardware, network, datasets and cache state. Test 1M synthetic listings, network partitions, duplicate and forged events, media loss, offline sync, mobile battery and traffic, three independently operated relays with one offline. No production claim until evidence.

## Primary references
- Nostr NIP-01: https://github.com/nostr-protocol/nips/blob/master/01.md
- NIP-99: https://github.com/nostr-protocol/nips/blob/master/99.md
- NIP-09: https://github.com/nostr-protocol/nips/blob/master/09.md
- Rust Nostr: https://docs.rs/nostr/0.45.7/nostr/
- Blossom: https://github.com/hzrd149/blossom
- libp2p NAT: https://libp2p.io/docs/hole-punching/
- Solana upgrade: https://solana.com/upgrades/alpenglow
- Solana fees: https://solana.com/developers/docs/core/fees
- Sui consensus: https://docs.sui.io/develop/sui-architecture/consensus
- Android background: https://developer.android.com/develop/background-work/background-tasks
- iOS background: https://developer.apple.com/documentation/backgroundtasks
