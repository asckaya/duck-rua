# Third-party code in this repository

`agentd` is Apache-2.0 (see `LICENSE`). Two things in this tree are not ours; a third is not in it
at all.

## `vendor/microduck` (the protocol crate, and the daemons)

The wire contract between the agent and `robotd` — every method name, every parameter struct, every
`deny_unknown_fields` — is `vendor/microduck/duck-ipc-proto`, Apache-2.0, built straight out of the
submodule [`pollen-robotics/microduck`](https://github.com/pollen-robotics/microduck). The same
checkout is where the simulator builds `robotd`/`tofd`/`mediad`/`mapd`. `git submodule update
--init` is what puts it there; the pin is the gitlink, so `cargo build` reads the protocol at
exactly the commit this repository records. Only its own licensing applies to those files; ours
does not overwrite them.

## `sim/microduck_sim`

The MuJoCo body server, Apache-2.0, copied from the sim tree of
[`pollen-robotics/microduck_rl`](https://github.com/pollen-robotics/microduck_rl)
(`src/mjlab_microduck/sim/`, named `training/microduck_rl/…` in the commit it was taken from). That
repository is pinned as the submodule `vendor/microduck_rl`, so the copy can be diffed against the
same tree a stack runs on. Attribution is in `sim/microduck_sim/__init__.py` and `sim/README.md`.
The one addition is `View`, the third-person camera stream, which is ours and Apache-2.0 like the
rest.

**Not vendored, on purpose:** the robot description — MJCF, meshes, actuator parameters, ~25 MB of
STL — is **CC-BY-NC-SA-4.0** in that tree's `pyproject.toml` and `LICENSE-MODELS.md`. Non-commercial
and share-alike: copying it here would put those terms on this repository. It is a submodule
(`vendor/microduck_rl`, beside the daemons in `vendor/microduck`), so the pin is a commit in this
repository's history and the licence stays with the files it covers.

## Runtime dependencies

Crates are declared in `Cargo.toml`; the panel's npm packages in `web/package.json`; the simulator's
Python packages in `sim/pyproject.toml` (`sim/uv.lock` holds the exact versions). Licences and
advisories for the crates are checked by `just deny` (`deny.toml`).
