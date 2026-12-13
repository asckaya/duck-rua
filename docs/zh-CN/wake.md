# 唤醒词

> [English](../wake.md) · **中文**

关键词检测器听名字；命中后开窗，ASR 转写，模型回答，扬声器说话。示例：`小鸭`。

## 关键词文件

每行一串拼音音节，`@` 后是命中时返回的标签：

```
x iǎo y ā @小鸭
```

`tokens.txt` 列出声母韵母。词表里没有的音节永远不会命中，而且不报错。同音字也会唤醒。
换名字：改 `deploy/wake-keywords.txt`（部署后 `~/agentd/models/kws/keywords.txt`），
跑 `cargo xtask wake-test`，重启服务。

## 模型

`~/agentd/models/kws/`：`encoder.onnx`（4.6 MB）、`decoder.onnx`、`joiner.onnx`、`tokens.txt`。
来自 k2-fsa `sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01`（Apache-2.0）。

## 配置

```toml
[wake]
enabled = true
model = "~/agentd/models/kws"
keywords = "~/agentd/models/kws/keywords.txt"
device = "plughw:CARD=aic3104,DEV=0"
threshold = 0.25
score = 1.0
threads = 1
rate = 16000
greeting = "我在"
follow_ms = 6000
barge_in = true

[vad]
model = "~/agentd/models/vad/silero_vad.onnx"
threshold = 0.5
min_silence_ms = 500
min_speech_ms = 250
max_speech_ms = 8000
```

`threshold` 低于 0.2 会误触发，高于 0.4 会听不到；0.25 是实测值。`greeting` 是只叫名字时的回答，
`follow_ms` 是之后的窗口。`barge_in` 允许说话打断播放（没有回声消除，它可能打断自己）。

`threads = 1` 实测最好：2.60 s 录音用 0.51 s（RTF 0.20），两线程 2.52 s。

## 句子边界

| 情况 | 条件 | 动作 |
|---|---|---|
| 名字后有话 | 命中后 ≥ 400 ms 语音 | 一轮对话 |
| 只叫名字 | 900 ms 内没有新句子 | 说 `我在`，开窗 |
| 命中但无声 | 窗口内没有语音 | 说 `我在` |

先把命中前 1500 ms 喂给 VAD，转写才包含名字。转写以 `然后`/`因为`/`但是` 结尾时再等 1.5 s
合并重转。`max_speech_ms` 是录音上限。

## 命令

```sh
agentd wake samples/hello.wav            # 录音里有没有名字
agentd listen                            # 命中 → 一句 → 一轮 → 说出来
agentd listen --once
agentd listen --recording take.wav
agentd listen --panel http://127.0.0.1:8770   # 用网页麦克风，不用 ALSA
```

## 测试

```sh
cargo xtask wake-test --model ~/agentd/models/kws --keywords ~/agentd/models/kws/keywords.txt
```

八句合成语音：四句该唤醒，三句不该，一句同音字该唤醒。错一句退出码 1。
真机上用 `journalctl --user -u agentd-listen`。

## 构建与服务

`wake` 需要 sherpa-onnx 与 onnxruntime（glibc），目标是 `aarch64-unknown-linux-gnu`，
两个 `.so` 放在 `~/agentd/lib`（rpath `$ORIGIN/../lib`）。其它 feature 仍是 musl 静态。

```sh
cargo xtask service install          # serve --web
cargo xtask service install listen   # 耳朵
journalctl --user -u agentd-listen -f
```
