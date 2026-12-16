# 客户端

> [English](../clients.md) · **中文**

| 传输 | 命令 | 客户端 |
|---|---|---|
| stdio | `serve --mcp` | 能起子进程的客户端 |
| streamable HTTP | `serve --http <addr>` | 手机、另一台机器、另一个 agent |

```sh
cargo build --release --features mcp,fake
cargo run -p agentd-test-support --example fake_duck -- /tmp/duck.sock &
./target/release/agentd --socket /tmp/duck.sock serve --mcp
```

`deploy/mcp.json` 用 `--socket` 指定 socket。

```sh
./target/debug/agentd serve --http 0.0.0.0:8771     # tools: http://0.0.0.0:8771/mcp
./target/debug/agentd serve --web --addr 0.0.0.0:8770 --http 0.0.0.0:8770
```

握手：

```sh
curl -s -X POST localhost:8771/mcp   -H 'content-type: application/json'   -H 'accept: application/json, text/event-stream'   -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}'
```

响应带 `mcp-session-id`，后续请求带回去；然后 `tools/list`、`tools/call` 与 stdio 相同。

默认只绑 `127.0.0.1`，绑别处启动时打印一行提示；没有内置认证。

## 内置循环

`agentd think "go look a metre away"`：每轮一个动作，滚动时域，最多 `[llm] max_steps` 步（默认 200），保留 24 条历史。
