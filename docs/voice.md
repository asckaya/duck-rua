# Voice
- `[asr]` and `[tts]` use OpenAI-compatible endpoints (`base`, `model`, `key`; TTS also `voice`, `format`, `sample_rate`, `play`).
- Speech turns: VAD -> ASR -> think loop -> streaming TTS; TTS streams clauses over one reused HTTP client.
- `[tts] play` names the playback command; empty means silent voice. `[camera] degrade` adds blur/noise/lower JPEG quality.
- Audio packets carry rate/channels; WAV is PCM16 mono.
