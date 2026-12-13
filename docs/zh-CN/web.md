# 面板前端

> [English](../../web/README.md) · **中文**

`web/` 是 React + TypeScript + Vite 源码，构建成单个
`crates/agentd-panel/assets/index.html` 并随二进制 `include_str!`。改前端后
`bun run build`，提交产物；CI 会重新构建并比对。详见 [`../../web/README.md`](../../web/README.md)。
