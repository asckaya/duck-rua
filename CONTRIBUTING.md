# Contributing
- Format with `cargo fmt --all`; lint with `cargo clippy --workspace --all-features`.
- Run `cargo test --workspace --all-features` and `cargo xtask docs`.
- No backward-compatibility shims: change signatures and delete dead paths.
- Keep comments only for non-obvious contracts or why; docs stay terse.
