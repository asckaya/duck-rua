# Third-party code in this repository

`agentd` is Apache-2.0 (see `LICENSE`). Two things in here are not ours.

## `vendor/duck-ipc-proto`

The wire contract between the agent and `robotd`: every method name, every parameter struct, every
`deny_unknown_fields`. It is copied verbatim from
[`pollen-robotics/microduck`](https://github.com/pollen-robotics/microduck) (`duck-ipc-proto`),
Apache-2.0, at the commit recorded in `vendor/duck-ipc-proto/HEAD_SHA`.

It is committed rather than downloaded so that a fresh clone builds, and so that a protocol change
arrives as a reviewable diff instead of as a surprise at runtime. The `.gitmodules` submodule
`vendor/microduck` is the checkout `cargo xtask sync-proto` reads it out of, and exists only for
moving the pin: `cargo build` never needs it. Only its own licensing applies to those files; ours
does not overwrite it.

## `sim/microduck_sim`

The MuJoCo body server, Apache-2.0, copied from the robot tree at
`training/microduck_rl/src/mjlab_microduck/sim/`. That tree — the meshes and training code beside
it — is not part of the public repository, so there is no upstream URL to point at for it.
Attribution is in `sim/microduck_sim/__init__.py` and `sim/README.md`. The one addition is `View`,
the third-person camera stream, which is ours and Apache-2.0 like the rest.

**Not vendored, on purpose:** the robot description — MJCF, meshes, actuator parameters, ~25 MB of
STL — is **CC-BY-NC-SA-4.0** in that tree's `pyproject.toml` and `LICENSE-MODELS.md`. Non-commercial
and share-alike: copying it here would put those terms on this repository. `sim/config.toml`’s
`repo =` points at a full checkout instead, and the licence travels with that checkout.

## Runtime dependencies

Crates are declared in `Cargo.toml`; the panel's npm packages in `web/package.json`; the simulator's
Python packages in `sim/pyproject.toml` (`sim/uv.lock` holds the exact versions). Licences and
advisories for the crates are checked by `just deny` (`deny.toml`).
