# Contributing

> **English** · [中文](docs/zh-CN/CONTRIBUTING.md)

## Before you commit

```sh
just            # fmt, TOML, clippy, six feature sets, tests, spelling, front-end output, doc links, licences
just test lint  # or just the ones you need
```

One commit, one thing, and the message says what changed and why that change is right. Commit only
when the tests are green.

## Code

- `agentd-core` pulls in no HTTP, no MCP, no JSON Schema; anything networked lives in `agentd-mcp` /
  `agentd-panel`.
- No `unsafe` (the workspace lint is `unsafe_code = "forbid"`).
- A new feature goes into `justfile`'s `matrix` in the same commit.
- A tool's name, description and schema are written once, in `crates/agentd-mcp/src/catalog.rs`;
  MCP, OpenAI and the panel all derive from it.
- Skill names are read from `robot.policies`, never written as literals.
- A moving tool must have an end state, a `stop` reason, and a `hint`.
- Changing the guard order also changes the tests in `crates/agentd-core/src/guard.rs` and
  `docs/contracts.md`.
- The protocol crate is `vendor/microduck/duck-ipc-proto`, built straight out of the submodule; a
  protocol update is a submodule pointer bump, and its diff gets read.
- Comments describe the mechanism and the constraint, not the history of the change.

## Submodules

The two official repositories are submodules: `vendor/microduck` (the protocol crate and the
daemons; the simulator builds them) and `vendor/microduck_rl` (MJCF, meshes, scenes;
CC-BY-NC-SA, never copied here). `git submodule update --init` once; the pins are commits in this
repository's history, so moving one is a reviewable change.

## Commands

- A repository command is a subcommand of one binary: `cargo xtask <name>`, listed in
  `xtask/src/main.rs` (`sim`, `demo`, `try`, `wake-test`, `service`, `deploy`, `docs`). A `just` recipe is one line and calls one of them.
- `scripts/` is not a home for shell. It holds the two Python servers that stand in for the
  models when no key is configured; a shell script that grows an `if` belongs in `xtask/`, where
  it compiles, has tests, and uses the same argument parsing as everything else.

## Front end

Sources are in `web/`. After a change, `just web` rebuilds; the output
`crates/agentd-panel/assets/index.html` is committed together with the sources, and CI rebuilds it
to compare.

## Docs

- Two trees, kept in step: English in place, Chinese under `docs/zh-CN/`. A change to one is a
  change to both, in the same commit.
- Write the present state: the interface, the numbers, the commands, what comes back. When a number
  changes, change it; the reason it changed does not stay in the page.
- A new page gets a row in `README.md`'s docs table; `cargo xtask docs` checks links and
  reachability.
- Proper nouns stay English in both trees: `guard`, `deadman`, `skill`, `harness`, `snapshot`,
  `stop`.
