# R1C web catalog evidence — 2026-11-28

Baseline 7223f66. Added an experimental signed PeopleMarket tag ["pm-photo", main SHA-256, thumbnail SHA-256], maximum eight references with unique main IDs, strict hash syntax. This is a PeopleMarket extension, not a standardized NIP-99 media field. Existing listings remain compatible with the local profile. Media is served only for an active signed event and a locally approved main/thumbnail pair; old, sold or deleted heads are excluded. The demonstration uses explicit in-memory approval of synthetic prepared images, not a real moderation workflow.

Read-only Russian catalog with responsive HTML/CSS, SQLite FTS search, details, escaped user text, lazy thumbnails, and verified JPEG reads with fallback. HTTP demonstration binds IPv4 loopback only, GET only, strict Host checks, no-store, CSP, nosniff, anti-framing, no external scripts or image URLs. Six artificial listings and geometric illustrations are generated in a temporary directory on the project disk; no real user data, passwords or keys are persisted. The process exits after 30 minutes idle.

Verification on DOM:
- Initial test-first run failed because the new interfaces were absent.
- cargo test --locked: 31 passed, 0 failed (29 prior and 2 new integration tests).
- cargo clippy --locked --all-targets -- -D warnings and cargo fmt --check: exit 0.
- cargo build --example web_catalog: exit 0.
- Actual HTTP server on 127.0.0.1:8787: scripts/smoke_web.py passed (six cards, Russian search, details, JPEG, headers, invalid routes, Host and method checks). Windows python alias failed; py -3 -X utf8 succeeded using installed Python 3.10.11. The server returned HTTP 200 on DOM.
- Tests also confirm invalid photo tags, duplicate media references, tampering, HTML escaping, local photo approval, fallback and deletion revocation.

Run: cargo run --locked --example web_catalog -- 8787
Then open http://127.0.0.1:8787/ on the same computer. In another terminal run py -3 -X utf8 scripts/smoke_web.py 8787 (or python3 scripts/smoke_web.py 8787).

Limitations: local single-operator demo, not production-safe HTTP hosting, no uploads, no independent media servers or Blossom API yet, no client accounts, persistent media moderation, real images, actual buying, chatting, payment or mobile installation. HTTP tests are not browser visual or performance tests. No scale benchmark or independent security review. Next: independent media endpoint experiment, safe user publishing and key lifecycle, moderation, then closed pilot. No additional paid model or external server.
