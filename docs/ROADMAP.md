# Roadmap

- R0: public charter, architecture, synthetic signed listing example, unit tests.
- R1: validated incoming NIP-99 events, revision/deletion handling, size/time/rate limits, local SQLite and multi-relay sync. Integration tests with two independent local relays.
- R2: media integrity, redundant uploads, mobile-safe cache and native P2P experiment; offline sync, failure tests.
- R3: Android and web catalog, owner-operated Telegram/MAX gateways, secure key lifecycle, clear ads and organic ranking tests.
- R4: portable transaction-linked reputation, moderation, appeals, privacy review, encrypted messaging using audited Nostr standards.
- R5: payment/delivery adapters using sandboxes, partner contracts, compliance, dispute workflow.
- R6: public pilot only after security review and measured latency, resource costs and failure recovery; benchmark optional Solana and Sui anchors; iOS and desktop releases.

Every release requires reproducible tests, documented limitations and no live secrets. Do not equate signed events with verified trades.
