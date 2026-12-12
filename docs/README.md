# Docs

> **English** · [中文](zh-CN/pages.md)

## Start here

- [`../README.md`](../README.md) — what this is, the three ways in, where it stands
- [`architecture.md`](architecture.md) — the five layers and the vocabulary
- [`contracts.md`](contracts.md) — the numbers and the orders

## By question

| You want to know | Read |
|---|---|
| The layers, the vocabulary, the rate contracts | [`architecture.md`](architecture.md) |
| Rates, gait windows, guard order, build constraints | [`contracts.md`](contracts.md) |
| When to use each of the 22 tools, and how `stop` is attributed | [`tools.md`](tools.md) |
| The panel, the two pictures, the `multipart` video stream | [`panel.md`](panel.md) |
| Voice endpoints, a reference deployment, what was measured | [`voice.md`](voice.md) |
| Say its name and it starts talking (wake words) | [`wake.md`](wake.md) |
| Getting onto a real duck, cross-compiling, who is driving | [`deploy.md`](deploy.md) |
| Dead zones, end reasons, scenes and ports | [`simulator.md`](simulator.md) |
| Claude / a phone / another agent connecting | [`clients.md`](clients.md) |
| The contract a training repo codes against (episodes, rewards, tasks) | [`interface.md`](interface.md) |

## The code is the document

- `crates/agentd-mcp/src/catalog.rs` — the source of truth for the 22 tools (name, description,
  JSON Schema)
- `crates/agentd-panel/src/routes.rs` — every panel route and its timeout
- `crates/agentd-core/src/guard.rs` — the guard order *is* the order of `check()`
- `crates/agentd-core/src/motion/` — the gait windows and the end conditions
- `cargo xtask try` — one command, everything running

## The Chinese tree

Every page here also exists in Chinese under [`zh-CN/pages.md`](zh-CN/pages.md), and the two pages
whose English lives next to its subject are mirrored there too: [`zh-CN/sim.md`](zh-CN/sim.md) is
the Chinese of [`../sim/README.md`](../sim/README.md), and [`zh-CN/web.md`](zh-CN/web.md) is the
Chinese of [`../web/README.md`](../web/README.md).

A new page also gets a row in `README.md`'s docs table, and must pass `docs-check`.
