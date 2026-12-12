# Clients

> **English** · [中文](zh-CN/clients.md)

Two transports, one set of tools:

| transport | command | client |
|---|---|---|
| stdio | `serve --mcp` | any MCP client that can spawn a subprocess (Claude Desktop, Claude Code, Codex) |
| streamable HTTP | `serve --http <addr>` | a phone, another machine, another agent |

```sh
cargo build --release --features mcp,fake
cargo run -p agentd-test-support --example fake_duck -- /tmp/duck.sock &
./target/release/agentd --socket /tmp/duck.sock serve --mcp
```

Put `deploy/mcp.json` into the client's configuration; it names the socket with `--socket`. Its
`command` is `agentd`, taken from PATH — installed on a duck that is `~/agentd/bin/agentd` (see
[`deploy.md`](deploy.md)) — and the client side may just as well use an absolute path on that line.

HTTP:

```sh
cargo build --features http
./target/debug/agentd serve --http 0.0.0.0:8771
# tools: http://0.0.0.0:8771/mcp
```

Sharing the port with the panel:

```sh
cargo build --features web,http
./target/debug/agentd serve --web --addr 0.0.0.0:8770 --http 0.0.0.0:8770
```

The handshake:

```sh
curl -s -X POST localhost:8771/mcp \
  -H 'content-type: application/json' \
  -H 'accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}'
```

The response carries `mcp-session-id`; later requests send it back. After that `tools/list` and
`tools/call` work exactly as they do over stdio.

By default it binds `127.0.0.1` only. Binding anywhere else prints one line at startup: whoever can
reach that port can drive this duck, and there is no authentication built in.

## The built-in agent loop

`agentd think "go look a metre away"` runs without an MCP client: it calls the model itself, one
action per turn, receding horizon, at most 8 steps, keeping 24 messages of history.
