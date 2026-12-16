# Clients
- `agentd serve --mcp` = stdio MCP; `agentd serve --http HOST:PORT` = MCP Streamable HTTP; `agentd serve --web --addr HOST:PORT` = panel, with `--http` mounting MCP on the same port.
- `--tools` selects catalog names; `--brief` uses first-sentence tool descriptions.
- HTTP host checks use `[panel] hosts`; loopback defaults are local-only.
- Every transport uses the same catalog, schemas, jobs and structured `Output`; no transport-specific tool behavior.
