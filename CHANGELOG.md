# Changelog

All notable changes are recorded here. Add entries under `[Unreleased]`; at release, rename that section to `[x.y.z] - YYYY-MM-DD` and tag the commit.

## [Unreleased]

## [0.3.0] - 2026-12-16

### Added
- Optional `SOUL.md` next to the config, appended to the system prompt.
- Configurable `max_steps` for the model-tool loop.
- Structured logging with filter control, `--log-file`, and text/JSON formats.

### Changed
- Panel prefers WebRTC for the head camera.
- Faster depth projection, single-write IPC, shared observation grids, and reused TTS streaming clients.
- Condensed documentation and comments around the remaining contracts.

### Removed
- Legacy daemon capability probing and unnecessary fallback paths.

## [0.2.5] - 2026-12-16
### Fixed
- Keep the language hint inside the user message so gateways do not reject a mid-transcript system message.

## [0.2.4] - 2026-12-14
### Fixed
- MCP schema removes a member refused by the daemon; host allow-list accepts any address literal.
- Release binaries include the HTTP feature and panel MCP mount.

## [0.2.3] - 2026-12-14
### Changed
- Head and observe read current head angles from measured joints.
- Deploy tooling reads the config from `~/.config/agentd/`.

## [0.2.2] - 2026-12-14
### Fixed
- A still camera frame waits for the camera instead of failing immediately.

## [0.2.1] - 2026-12-14
### Added
- Timed-out episodes can be read back and reset.

## [0.2.0] - 2026-12-13
### Added
- In-process fake backend and the policy-facing tool shapes.

## [0.1.0] - 2026-12-12
### Added
- Initial control layer an agent can hold.
