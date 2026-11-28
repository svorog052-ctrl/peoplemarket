# R1A evidence — 2026-11-28

Baseline: d9c6aff. Previous GitHub Actions run 46128913302 completed successfully. On DOM, the new integration test first failed to compile because the ingress and catalog APIs did not exist. Implemented the APIs and ran `cargo test --locked`: 4 original + 7 integration tests passed. `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo run --locked --example signed_listing` exited 0.

Scope: bounded incoming kind 30402 events, typed errors, signature checks, deterministic in-memory revision selection. No network, persistence, deletion, real keys, user data, Markdown renderer, operator abuse limits, payments or production safety. Incoming decimal claims are supported; R0 signing API remains integer-only. Strict profile is not full NIP-99 compliance. Audit originals remain local, derived architecture and plan are public.

Independent review of R1A remains a release gate before real network ingestion. Do not treat test count as security assurance.