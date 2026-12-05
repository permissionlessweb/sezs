# sezs-zec-watcher

Watches the event's Zcash mainnet wallet with a **full viewing key only** and
reports memo-matched, confirmed payments to `sezs-server` over loopback.
Standalone cargo workspace (its zcash dependencies are not part of the main
`crates/` workspace).

```
cargo test
cargo build --release
```

Configuration, file paths and permissions, and bring-up: `docs/PAYMENTS-ZEC.md`.
An example unit is in `sezs-zec-watcher.service`.
