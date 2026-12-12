# Voice

> **English** · [中文](zh-CN/voice.md)

The ear and the mouth are two independent OpenAI-compatible endpoints, each with its own `base` /
`model` / `key`.

```toml
# ~/.config/agentd/agentd.toml; the panel's gear icon fills the same thing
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
```

There is no layer of environment variables: the file is the only source, and `--config` only names
which file to read.

With nothing configured, `Voice::silent()` is in force and `observe` says so plainly:
`voice:{asr:false,tts:false}`.

## Out of the duck's mouth

`[tts] play` takes a command that reads stdin, and the sentence comes out of **this robot's**
speaker:

```toml
[tts]
play = "aplay -q -D duck_playback -t raw -f S16_LE -r {rate} -c {channels}"
```

`{rate}` and `{channels}` come from the stream itself; leave `play` empty and the robot has no
mouth, so the sound only plays in the browser.

On the board `/etc/asound.conf` declares `duck_playback` (`dmix`, 48 kHz stereo, `ipc_perm 0666`),
and xiaozhi shares the card with `agentd`. `aplay`'s `plug` layer turns 24 kHz mono into the
device's format.

**When it speaks** — three triggers, no fourth:

| trigger | where the sound comes from |
|---|---|
| someone talks to the duck (`POST /api/voice`) | the duck with `play` configured, the page otherwise |
| the model calls `speak` itself | the duck |
| someone presses "say something" on the panel (`POST /api/speak`) | the duck with `play` configured, the page otherwise |

Typing into the chat makes no sound: only the three triggers above speak. `say` plays the duck's own
sound library, not synthesised speech.

## Endpoints

**ASR**: `POST {base}/audio/transcriptions`, multipart (`file` + `model` + `response_format=json`,
optionally `language`), answering `{"text": …}`. The browser's `audio/webm;codecs=opus` works as it
is.

**TTS**: `POST {base}/audio/speech`, JSON `{model, input, voice, response_format}`, answering raw
audio bytes. The container is whatever the response's `Content-Type` says; with `stream: true` it is
a stream of `audio.speech.chunk` events.

One request times out after 30 s, and a response body is capped at 10 MB.

## A reference deployment

```sh
uv pip install -U "vllm[audio]"                 # vllm >= 0.16
vllm serve Qwen/Qwen3-ASR-1.7B --port 8000

uv pip install vllm-omni
vllm serve Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice \
  --deploy-config vllm_omni/deploy/qwen3_tts.yaml \
  --omni --port 8091 --trust-remote-code \
  --stage-overrides '{"0":{"enforce_eager":true},"1":{"enforce_eager":true}}'
```

Alternatives: Kokoro-82M (Apache-2.0, 8 languages, no cloning, and Kokoro-FastAPI serves
`/v1/audio/speech` directly); for cloning, CosyVoice3 or VoxCPM2 (native in vLLM-Omni).

## Inference on the board

The RK3566's NPU has no runtime on community Armbian (no `librknnrt.so`); `sherpa-onnx` has
rk3566 streaming ASR models (zipformer small, about 58 MB), and TTS only on CPU (RTF 0.5–1.5,
competing for cores with the 50 Hz control loop). The way to deploy is to keep ASR/TTS on a machine
with a GPU and let the board speak HTTP.

## What was measured

| item | value |
|---|---|
| ASR, 3 s of audio | 1.16 s |
| ASR, 14 s of audio | 0.79 s |
| TTS first character (`stream: true`, TTFB) | 0.117 s |
| TTS steady state | 3.1 s to produce 2.3 s of speech |
| 2 s of silence into ASR | `"Ah."` comes back (a hallucination) |

Silence is caught by the client (the panel's RMS gate); the server does not decode containers and
makes no such judgement.
