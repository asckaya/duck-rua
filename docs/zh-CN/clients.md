# Clients

> [English](../clients.md) · **中文**

两种传输，同一套 tool：

| 传输 | 命令 | 客户端 |
|---|---|---|
| stdio | `serve --mcp` | 能起子进程的 MCP 客户端（Claude Desktop、Claude Code、Codex） |
| streamable HTTP | `serve --http <addr>` | 手机、另一台机器、别的 agent |

```sh
cargo build --release --features mcp,fake
cargo run -p agentd-test-support --example fake_duck -- /tmp/duck.sock &
./target/release/agentd --socket /tmp/duck.sock serve --mcp
```

把 `deploy/mcp.json` 放进客户端配置，它用 `--socket` 指出 socket。里面的 `command` 是
`agentd`，走 PATH：装到鸭子上的路径是 `~/agentd/bin/agentd`（见 `docs/deploy.md`），客户端那边
把这一行改成绝对路径也行。

HTTP：

```sh
cargo build --features http
./target/debug/agentd serve --http 0.0.0.0:8771
# tools: http://0.0.0.0:8771/mcp
```

和面板共用端口时：

```sh
cargo build --features web,http
./target/debug/agentd serve --web --addr 0.0.0.0:8770 --http 0.0.0.0:8770
```

握手：

```sh
curl -s -X POST localhost:8771/mcp \
  -H 'content-type: application/json' \
  -H 'accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}'
```

响应带 `mcp-session-id`，后续请求带上它。之后 `tools/list`、`tools/call` 与 stdio 完全一致。

默认只绑 `127.0.0.1`。绑到其他地址时启动打印一行提示：能连上端口的人可以驱动这台鸭子，没有内建
鉴权。

## 内置 agent loop

`agentd think "去 1 米外看看"` 不带 MCP 客户端也能跑：它自己调模型，一轮决定一个动作，
`receding horizon`，最多 8 步，历史保留 24 条。
