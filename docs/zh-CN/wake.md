# 唤醒词

> [English](../wake.md) · **中文**

唤醒词就是鸭子听见自己名字的方式。本文用「小鸭」当示例；换成你家的名字，只改一个文件，
不碰代码。

跑的是 **keyword spotter**：5 MB 的 zipformer，只解码"这四个音节的路径出现了没有"，100 ms
一帧，在板子上占一个核的一小部分。

```
麦克风 → arecord（16 kHz 单声道）→ Ears（KWS）→ 命中
                                    ↓
                          录到静音为止 → ASR → 模型 → 工具 → 喇叭
```

## 关键词是一串拼音音节

模型在拼音上训练；关键词文件一行一个：

```
x iǎo y ā @小鸭
```

`@` 后面是命中时报回来的标签——人看见的是汉字，模型看见的是音节。`tokens.txt` 里是声母和
韵母（`x`、`iǎo`、`y`、`ā`），**关键词里出现一个词表里没有的音节，这一行就永远匹配不
到**，而且不会有任何报错。改关键词之后先跑 `type` 一遍词表，再跑一次 `cargo xtask wake-test`。

同音字是同一个词：写「小鸭」，说「小丫」「晓鸦」也会唤醒它。这是拼音方案的必然结果，不是
缺陷——名字的读音就是唤醒条件，写哪个字是输入法的事。

换名字：把 `deploy/wake-keywords.txt`（部署后是 `~/agentd/models/kws/keywords.txt`）里那一行
改成你自己的音节，重跑一次 `cargo xtask wake-test` 看误报和漏报，再 `cargo xtask service restart listen`。

## 模型文件

`~/agentd/models/kws/` 下四个文件，名字固定：

| 文件 | 大小 | 说明 |
| --- | --- | --- |
| `encoder.onnx` | 4.6 MB | zipformer，int8 |
| `decoder.onnx` | 177 KB | |
| `joiner.onnx` | 64 KB | |
| `tokens.txt` | 1.6 KB | 拼音声母韵母表 |

来源是 k2-fsa 的 `sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01`（Apache-2.0，
`https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/`），包里是
`*-epoch-12-avg-2-chunk-16-left-64.int8.onnx` 这样的长名字，部署时改成上表的名字即可。
包里自带的 `test_wavs/` 是**负样本**（它们不该命中），别拿它们判断模型好坏。

## 设置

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

`threshold` 是最要紧的一个：低于 0.2 会把日常对话听成名字，高于 0.4 就听不见名字了。
0.25 是在鸭子身上跑出来的值，换房间、换麦克风都要重测。

`greeting` 是只喊名字时回的那句话，空字符串让它只开窗口不出声。`follow_ms` 是那句话之后
麦克风还开多久：窗口里说的话不用再喊一次名字。`[vad]` 一节见下面「一句话在哪里结束」。

`barge_in` 让一句话打断正在说的那句：说话时仍然听着唤醒词，命中就停下播放、把这句话当成
新一轮请求。没有回声消除，鸭子自己的回答里出现「小鸭」会打断自己——真机上先听一遍再决定
要不要关掉。`--recording` 时不打断：文件是耳朵唯一能听到的东西。

`threads = 1` 是实测值：同一段 2.60 s 的录音，鸭子上一线程 **0.51 s（RTF 0.20）**、两线程
2.52 s、四线程 3.97 s。官方 C++ 程序在同模型上是 `RTF 0.65`。

怀疑它慢的时候，`agentd listen --trace`（或 `agentd wake --trace`）会打计数器：多少帧、几次
accept、几次 decode、各自花了多少毫秒。

## 一句话在哪里结束

`silero_vad.onnx`（629 kB，同一份 asr-models 发布）决定一句话从哪里开始、到哪里结束。
音量门限做不到这件事：房间有底噪，一个词又可能很轻，于是呼吸会变成一句，名字的尾音会被
送去转写。

规则有三条：

| 情况 | 判据 | 结果 |
|---|---|---|
| 名字之后还有话 | 命中点之后 ≥ 400 ms 语音 | 按请求处理：转写 → 一轮对话 |
| 只有名字 | 命中点之后 < 400 ms，且 900 ms 内没有新的一句 | 应答「我在」，开 `follow_ms` 的窗口 |
| 命中但没有语音 | 窗口内检测不到一句 | 仍然应答「我在」：命中本身就是有人说了这个名字 |

命中之前 1500 ms 的音频会先喂给检测器：它只在看到语音起点时才开一段，从词中间开始喂就再也
等不到起点。名字和句首都在这段里，转写因此是完整的「小鸭，往前走两步」。
窗口里的话是独立录音，前面有 250 ms 的语音才算一句。

转写以「然后」「因为」「但是」这类连接词结尾时不算说完：`listen` 再听 1.5 s，把两段合起来
重新转写一次。判据是 `JOINING` 表加 `ends_with`，不是语义模型。

`max_speech_ms` 是上限：再吵的房间也不能一直录。

## 两个命令

```sh
# 一个录音里有没有这个词（桌面测试）
agentd wake samples/hello.wav

# 真听麦克风：命中 → 录一句 → ASR → 一轮对话 → 从喇叭里说出来
agentd listen
agentd listen --once                      # 只做一轮
agentd listen --recording take.wav        # 用录音代替麦克风，一轮
agentd listen --vad ~/agentd/models/vad/silero_vad.onnx
agentd listen --panel http://127.0.0.1:8770 # 从面板的麦克风取声音，不用 ALSA
```

`listen` 每次命中都会重新起一个 `arecord`，应答之后也会：模型思考的那几秒里没有人读管道，
一个跨过去的设备会把上一轮的房间噪音、或者鸭子自己的应答，当成下一句的开头。

`--panel`（或配置里的 `[wake] panel`）把麦克风换成浏览器：`listen` 订阅面板的
`GET /api/mic`，页面每 100 ms 推一块 16 kHz 单声道上去。仿真机没有声卡，护栏、唤醒、
答题、`[tts] play` 推回 `/api/play` 出声，整条链路都在。设备上没有浏览器时 `--panel` 比
`arecord` 多两次网络跳转，真机仍然用 ALSA。

## 怎么测

```sh
cargo xtask wake-test --model ~/agentd/models/kws --keywords ~/agentd/models/kws/keywords.txt
```

它用现成的 TTS 合成八句话——四句该唤醒（「小鸭」「小鸭，往前走两步」「你好小鸭」「小鸭小鸭」），
三句不该（「你好，小青蛙」「今天天气不错」「往前走吧」），再加一句同音字（「小丫，你来一下」，
该唤醒），降采样到 16 kHz，逐条问 `agentd wake`。加 `--socket` 还会把最像真的一句
（「小鸭，往前走两步」）整个
走一遍：唤醒 → 转写 → 模型 → 工具 → 回答，要求真的调用了工具。

在仿真器上跑（安全：它真的会走）：

```sh
S=$(cargo xtask sim get state)
cargo xtask wake-test --model /tmp/kws-pc --keywords /tmp/kws-pc/keywords.txt \
    --socket "$S/duck.sock" --tof "$S/tofd.sock"
```

八句里错一句就退出 1。合成样本上 8/8；真机以 `journalctl --user -u agentd-listen` 为准。

## 构建目标

其它 feature 用 `aarch64-unknown-linux-musl` + `rust-lld` 交叉编译，链出来的是一个不依赖
任何东西的文件。`wake` 不行：sherpa-onnx 是 C++，要 `libsherpa-onnx-c-api.so` 与
`libonnxruntime.so`（共 41 MB），两者都是 glibc 的。于是 `wake` 走
`aarch64-unknown-linux-gnu` + `aarch64-linux-gnu-gcc`，板子上多两个 `.so` 和一个
`~/agentd/lib`：

```
~/agentd/bin/agentd        rpath = $ORIGIN/../lib
~/agentd/lib/libsherpa-onnx-c-api.so
~/agentd/lib/libsherpa-onnx-cxx-api.so
~/agentd/lib/libonnxruntime.so
```

不带 `wake` 时仍然是 musl 静态；带 `wake` 时是 gnu 目标 + 两个 `.so`。

## 一个用户单元

```sh
cargo xtask service install            # 面板：agentd serve --web
cargo xtask service install listen     # 耳朵：agentd listen
```

`listen` 常驻时没有 stdin；每一轮写到 journal：
`journalctl --user -u agentd-listen -f`。

## 它不做什么

- **不分人声和噪音**：能量门限只用来判断句子说完了没有，不是 VAD。想在吵的地方用，先加
  silero-vad。
- **不能打断**：说话期间麦克风是关着的（正在放自己说的话）；喊第二遍要等它说完。
- **不在面板里**：网页上的麦克风按钮还是浏览器自己的识别，与这里的耳朵是两条路。两条路
  最终都进 `/api/voice` 同一个回合，回答一致。
