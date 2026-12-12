# Voice

> [English](../voice.md) · **中文**

耳朵和嘴是两个独立的 OpenAI 兼容端点，各自一套 `base` / `model` / `key`。

```toml
# ~/.config/agentd/agentd.toml；面板的齿轮里也能填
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

没有环境变量这一层：文件是唯一来源，`--config` 只是指名读哪个文件。

未配置时 `Voice::silent()` 生效，`observe` 如实报 `voice:{asr:false,tts:false}`。

## 从鸭子嘴里说出来

`[tts] play` 填一条读 stdin 的播放命令，句子就从**这台机器人**的喇叭出来：

```toml
[tts]
play = "aplay -q -D duck_playback -t raw -f S16_LE -r {rate} -c {channels}"
```

`{rate}` / `{channels}` 由流自己给出；空着则机器人没有嘴，声音只在浏览器里响。

板子上 `/etc/asound.conf` 声明了 `duck_playback`（`dmix`，48 kHz 立体声，`ipc_perm 0666`），
xiaozhi 与 `agentd` 共用声卡。`aplay` 的 `plug` 层把 24 kHz 单声道转成设备格式。

**什么时候会说话**——三种，没有第四种：

| 触发 | 出声位置 |
|---|---|
| 有人对着鸭子说话（`POST /api/voice`） | 配了 `play` 就是鸭子，否则是页面 |
| 模型主动调 `speak` 工具 | 鸭子 |
| 面板上按“说一句”（`POST /api/speak`） | 配了 `play` 就是鸭子，否则是页面 |

打字聊天不出声：只有上表三种触发会说话。`say` 播的是鸭子自带的音效库，不是合成语音。

## 端点

**ASR**：`POST {base}/audio/transcriptions`，multipart（`file` + `model` + `response_format=json`，
可选 `language`），回 `{"text": …}`。浏览器录音的 `audio/webm;codecs=opus` 直接可用。

**TTS**：`POST {base}/audio/speech`，JSON `{model, input, voice, response_format}`，回裸音频字节。
容器以响应头 `Content-Type` 为准；`stream: true` 时是 `audio.speech.chunk` 事件流。

单次请求超时 30 s，响应体上限 10 MB。

## 参考部署

```sh
uv pip install -U "vllm[audio]"                 # vllm >= 0.16
vllm serve Qwen/Qwen3-ASR-1.7B --port 8000

uv pip install vllm-omni
vllm serve Qwen/Qwen3-TTS-12Hz-1.7B-CustomVoice \
  --deploy-config vllm_omni/deploy/qwen3_tts.yaml \
  --omni --port 8091 --trust-remote-code \
  --stage-overrides '{"0":{"enforce_eager":true},"1":{"enforce_eager":true}}'
```

备选：Kokoro-82M（Apache-2.0，8 语言，不能克隆，Kokoro-FastAPI 直接给 `/v1/audio/speech`）；
需要克隆时 CosyVoice3 或 VoxCPM2（vLLM-Omni 原生）。

## 板载推理

RK3566 的 NPU 在社区 Armbian 上没有运行时（无 `librknnrt.so`）；`sherpa-onnx` 有 rk3566 的
流式 ASR 模型（zipformer small，约 58 MB），TTS 只有 CPU 版（RTF 0.5–1.5，与 50 Hz 控制环争核）。
部署方式是把 ASR/TTS 放在有 GPU 的机器上，板子只发 HTTP。

## 实测

| 项 | 值 |
|---|---|
| ASR 3 s 音频 | 1.16 s |
| ASR 14 s 音频 | 0.79 s |
| TTS 首字（`stream: true`，TTFB） | 0.117 s |
| TTS 稳态 | 2.3 s 语音用 3.1 s |
| 静音 2 s 送进 ASR | 返回 `"Ah."`（幻觉） |

静音由客户端拦下（面板的 RMS 门限），服务端不解码容器、不做这个判断。
