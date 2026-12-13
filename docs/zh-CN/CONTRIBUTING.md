# 贡献

> [English](../../CONTRIBUTING.md) · **中文**

```sh
cargo fmt --all
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
just matrix
just docs-check
typos
```

规则：

- 每个工具一个配置文件，不要合并（每个检查只读一个文件名）。
- 工具名与描述只写在 catalog 里。
- 注释解释“为什么”；删掉没有损失的就删掉。
- `docs/` 每页都有 `docs/zh-CN/` 镜像，改一边就是改两边。
- 新脚本放进 `xtask/`，不放 `scripts/`。
