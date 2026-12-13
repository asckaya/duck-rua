# Contributing

```sh
cargo fmt --all
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
just matrix          # six feature combinations
just docs-check      # links
typos
```

Rules:

- One config file per tool; do not merge them (each check reads one filename).
- The catalog is the only place a tool name or description is written.
- A comment explains *why*; if deleting it loses nothing, delete it.
- Every page in `docs/` has a Chinese mirror under `docs/zh-CN/`; a change to one is a change to both.
- New scripts go in `xtask/`, not `scripts/`.
