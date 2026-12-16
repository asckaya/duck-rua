# Wake and listen
- `agentd wake --wav FILE` spotter trace; `agentd listen` runs microphone -> wake -> VAD -> ASR -> think -> TTS.
- `[wake]` selects `model`, `keywords`, `device`, `threshold`, `score`, `threads`, `rate`, `greeting`, `follow_ms`, `barge_in`, optional `panel`.
- `[vad]` selects the silero VAD model and speech/silence thresholds; `--recording`, `--once`, `--trace` are diagnostic switches.
- The panel can relay `/api/mic` PCM and `/api/heard` events; `--panel` overrides `[wake] panel`.
