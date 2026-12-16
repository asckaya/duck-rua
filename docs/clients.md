# Clients

> **English** · [中文](zh-CN/clients.md)

| transport | command | client |
|---|---|---|
| stdio | `serve --mcp` | any client that spawns a subprocess |
| streamable HTTP | `serve --http <addr>` | a phone, another machine, another agent |

```sh
cargo build --release --features mcp,fake
cargo run -p agentd-test-support --example fake_duck -- /tmp/duck.sock &
./target/release/agentd --socket /tmp/duck.sock serve --mcp
```

`deploy/mcp.json` names the socket with `--socket`.

```sh
./target/debug/agentd serve --http 0.0.0.0:8771     # tools: http://0.0.0.0:8771/mcp
./target/debug/agentd serve --web --addr 0.0.0.0:8770 --http 0.0.0.0:8770
```

Handshake:

```sh
curl -s -X POST localhost:8771/mcp \
  -H 'content-type: application/json' \
  -H 'accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"curl","version":"1"}}}'
```

The response carries `mcp-session-id`; send it on later requests. Then `tools/list` and `tools/call`
as over stdio.

Default bind is `127.0.0.1`; anything else prints one line at startup. No authentication.

A request whose `Host` is an IP literal, `localhost`, or a name listed under `[panel] hosts` is
served; anything else is refused with `403`. That is the DNS-rebinding guard — a page cannot make
the duck answer to a name that is not its own, while a duck reached by its own address needs no
setting at all:

```toml
[panel]
hosts = ["radxa-zero3"]
```

## Built-in loop

`agentd think "go look a metre away"`: one action per turn, receding horizon, at most
`[llm] max_steps` model-tool steps (default 200), 24 messages of history.
