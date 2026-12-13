# Voice

> **English** · [中文](zh-CN/voice.md)

ASR and TTS are two independent OpenAI-compatible endpoints.

```toml
[asr]
base = "http://127.0.0.1:8000/v1"
model = "Qwen/Qwen3-ASR-1.7B"
language = "zh"

[tts]
base = "http://127.0.0.1:8091/v1"
model = "Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice"
voice = "vivian"
format = "wav"
sample_rate = 24000
play = "aplay -q -D duck_playback -t raw -f S16_LE -r {rate} -c {channels}"
```

The file is the only source; no environment variables. With nothing configured `Voice::silent()`
applies and `observe` says `voice:{asr:false,tts:false}`.

`play` reads PCM on stdin and writes it to this robot's speaker; `{rate}` and `{channels}` come from
the stream. Empty `play` = no mouth; sound only plays in the browser.

Speech is triggered by exactly three things: a person talking to the duck (`POST /api/voice`), the
model calling `speak`, or `POST /api/speak`. Typing in the chat is silent.

## Endpoints

- ASR: `POST {base}/audio/transcriptions`, multipart `file` + `model` + `response_format=json`,
  optional `language`; answers `{"text": …}`. Browser `audio/webm;codecs=opus` works as is.
- TTS: `POST {base}/audio/speech`, JSON `{model, input, voice, response_format}`, raw audio bytes.
  `stream: true` gives `audio.speech.chunk` events.

30 s timeout per request, 10 MB response cap.

## Reference deployment

```sh
uv pip install -U "vllm[audio]"        # vllm >= 0.16
vllm serve Qwen/Qwen3-ASR-1.7B --port 8000

uv pip install vllm-omni
vllm serve Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice \
  --deploy-config vllm_omni/deploy/qwen3_tts.yaml \
  --omni --port 8091 --trust-remote-code \
  --stage-overrides '{"0":{"enforce_eager":true},"1":{"enforce_eager":true}}'
```

Alternatives: Kokoro-82M (Kokoro-FastAPI), CosyVoice3 / VoxCPM2 for cloning.

## Measured

| item | value |
|---|---|
| ASR, 3 s audio | 1.16 s |
| ASR, 14 s audio | 0.79 s |
| TTS TTFB (`stream: true`) | 0.117 s |
| TTS steady state | 3.1 s for 2.3 s of speech |
| 2 s of silence into ASR | `"Ah."` (hallucination) |

Silence is caught by the client (panel RMS gate), not the server.
