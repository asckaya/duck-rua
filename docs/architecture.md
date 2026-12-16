# Architecture
```
client (LLM / MCP / panel) -> catalog + dispatcher + guard -> Duck IPC / Eyes / Voice -> robotd, mediad, tofd, mapd, LLM/ASR/TTS
```
- `agentd-core`: IPC (`RpcClient`), `Duck`, guard, motion, observation, tof/map watchers, depth, voice/speaker.
- `agentd-mcp`: tool catalog (`catalog.rs`), dispatch/jobs (`tools/`), MCP stdio/HTTP (`server.rs`), OpenAI loop (`think/`), speech, camera resize.
- `agentd-panel`: Axum page, JSON/SSE/WebSocket, shared camera feeds, config persistence.
- `agentd`: CLI (`observe`, `goto`, `step`, `walk`, `where`, `act`, `stop`, `serve`, `wake`, `listen`, `think`).
- State is pushed over Unix-socket watch channels; tools read cached `Arc`s. Motion is job-based and serialized through `Lease`.
