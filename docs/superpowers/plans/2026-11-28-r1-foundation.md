# R1 Foundation Implementation Plan

> For agentic workers: use test-driven-development and verification-before-completion; execute each block with evidence.

Goal: safe, deterministic ingestion before any external network traffic.
Spec: docs/ARCHITECTURE_R1.md. Stack: Rust, pinned Nostr SDK.

## Block A — strict validation and catalog
- [x] Write tests in tests/r1_validation.rs for valid decimal, tamper, invalid kind, missing and duplicate tags, controls/bidi, future timestamp, oversized input and revision ordering.
- [x] Observe failures before implementing.
- [x] Create src/validation.rs: typed errors, validate_received_json(&str,u64), private ValidatedListing fields + event/id getters. Limit before parse; verify signature after structural checks.
- [x] Create src/catalog.rs: Catalog::insert(ValidatedListing) -> InsertOutcome; Catalog::get(PublicKey,&str) -> Option<&ValidatedListing>. Equal timestamp resolves to lowest event id, old/replayed events do not change state.
- [x] Make R0 sign() invoke incoming profile validation and check city/trim/control. Preserve example.
- [x] Run cargo fmt --check, cargo test --locked, cargo run --locked --example signed_listing; review git diff and report.

## Block B — persistence, moderation preconditions, deletion
- [ ] Plan NIP-09 ownership, timestamps and id/address tombstones; no cross-author deletion, stale-event resurrection or unbounded tombstone accumulation. Write restart and replay tests before code.
- [ ] Add persistent indexed storage with atomic transactions, migration tests, export/import, limits by author/operator and deterministic revisions, and safe deletion semantics.
- [ ] Compare SQLite for portable local cache and PostgreSQL for operator search. Do not add a database server globally without approval.
- [ ] Add 3 local test relay instances, independent endpoints, partition/reconnect, dedup and explicit acknowledgement policy. Document what is not yet a real independent operator.

## Block C — media and web slice
- [ ] Two storage endpoints, SHA-256, bounds, EXIF removal, quarantine, verified reads and failover.
- [ ] PWA listing/search/detail and honest signed-author status, accessible responsive UI, no ads in organic ranking.
- [ ] Synthetic dataset, 10k adversarial events, measured resource/time budget, fault injection, reproducible report. No real user info or live transactions.

## Block D — pilot gate
- [ ] Threat model and key recovery, moderation/report/appeal, terms and privacy/legal review, independent operator, real cost estimate.
- [ ] One category and region; clear pilot metrics. Separate commercial bot/ads code and secrets.
- [ ] Payments, delivery, native P2P and blockchain remain gated; see spec.
