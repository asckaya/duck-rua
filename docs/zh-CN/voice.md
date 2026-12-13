# 语音

> [English](../voice.md) · **中文**

ASR 与 TTS 是两个独立的 OpenAI 兼容端点。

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

文件是唯一来源，没有环境变量。都不配时 `Voice::silent()`，`observe` 显示
`voice:{asr:false,tts:false}`。

`play` 从 stdin 读 PCM 并写到本机扬声器；`{rate}`、`{channels}` 来自流。`play` 为空就是没有嘴，
声音只在浏览器里放。

只有三种情况会说话：有人对鸭子说话（`POST /api/voice`）、模型调用 `speak`、`POST /api/speak`。
在聊天框里打字不会出声。

## 端点

- ASR：`POST {base}/audio/transcriptions`，multipart `file` + `model` + `response_format=json`，
  可选 `language`；返回 `{"text": …}`。浏览器的 `audio/webm;codecs=opus` 可直接用。
- TTS：`POST {base}/audio/speech`，JSON `{model, input, voice, response_format}`，返回音频字节。
  `stream: true` 返回 `audio.speech.chunk` 事件。

单请求 30 s 超时，响应体上限 10 MB。

## 实测

| 项 | 值 |
|---|---|
| ASR，3 s 音频 | 1.16 s |
| ASR，14 s 音频 | 0.79 s |
| TTS 首字节（`stream: true`） | 0.117 s |
| TTS 稳态 | 2.3 s 语音用 3.1 s |
| 2 s 静音进 ASR | 返回 `"Ah."`（幻觉） |

静音由客户端（面板 RMS 门限）拦截，服务端不做判断。
