# Panel
`agentd serve --web --addr HOST:PORT` serves the page and APIs; `--http` shares the port for MCP.
- `GET /`, `/api/status`, `/api/state`, `/api/skills`, `/api/sounds`, `/api/tof`, `/api/peer`, `/api/openapi.json`, `/api/docs`.
- `GET /api/frame`, `/api/frame.mjpg`, `/api/view`, `/api/view.mjpg` (shared latest-frame feeds).
- `GET/POST /api/config`; `POST /api/test`, `/api/chat` (SSE), `/api/chat/new`, `/api/voice` (SSE), `/api/speak`, `/api/tool`, `/api/teleop`, `/api/play`, `/api/mic`, `/api/heard`.
- `GET /api/play`, `/api/mic`, `/api/heard` stream SSE; `/api/mic.ws` is WebSocket PCM upload at 16 kHz mono.
- `GET /api/openapi.json`, `/api/docs` describe the routes. Config writes strip keys to `key_set` and only replace a key when the base URL is unchanged.
