# Wake words

> **English** · [中文](zh-CN/wake.md)

A wake word is how the duck hears its own name. This document uses `小鸭` as the example; to swap in
your own name you change one file and touch no code.

What runs is a **keyword spotter**: a 5 MB zipformer that only decodes "did the path through these
four syllables appear", one frame every 100 ms, taking a fraction of one core on the board.

```
microphone → arecord (16 kHz mono) → Ears (KWS) → a hit
                                    ↓
                          record until silence → ASR → model → tools → speaker
```

## A keyword is a run of pinyin syllables

The model is trained on pinyin, and the keyword file holds one per line:

```
x iǎo y ā @小鸭
```

What follows `@` is the label reported back on a hit — a person sees characters, the model sees
syllables. `tokens.txt` holds initials and finals (`x`, `iǎo`, `y`, `ā`), and **a keyword containing
one syllable the vocabulary does not have can never match**, silently. After changing a keyword, run
`type` over the vocabulary once and then `cargo xtask wake-test` once.

Homophones are the same word: written `小鸭`, spoken `小丫` or `晓鸦`, it still wakes. That is what a
pinyin scheme necessarily does, not a defect — the sound of the name is the condition for waking, and
which character you write is the input method's business.

To change the name: edit that line of `deploy/wake-keywords.txt` (after deployment,
`~/agentd/models/kws/keywords.txt`) to your own syllables, run `cargo xtask wake-test` again to see
the false accepts and the misses, then `cargo xtask service restart listen`.

## The model files

Four files in `~/agentd/models/kws/`, with fixed names:

| file | size | what it is |
| --- | --- | --- |
| `encoder.onnx` | 4.6 MB | the zipformer, int8 |
| `decoder.onnx` | 177 KB | |
| `joiner.onnx` | 64 KB | |
| `tokens.txt` | 1.6 KB | the pinyin initials and finals |

They come from k2-fsa's `sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01` (Apache-2.0,
`https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/`); the archive's long names —
`*-epoch-12-avg-2-chunk-16-left-64.int8.onnx` and the like — are renamed to the table's names at
deployment. The `test_wavs/` inside the archive are **negative samples** (they should not match); do
not use them to judge the model.

## Settings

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

`threshold` is the one that matters: below 0.2 ordinary conversation starts sounding like its name,
above 0.4 it stops hearing the name. 0.25 was measured on the duck, and a new room or a new
microphone means measuring again.

`greeting` is what it says when the name alone is called, and an empty string makes it open the
window silently. `follow_ms` is how long the microphone stays open after that: what is said inside
the window needs no second call of the name. The `[vad]` section is under "where a sentence ends"
below.

`barge_in` lets a sentence interrupt the one being spoken: it keeps listening for the wake word while
it talks, and a hit stops playback and treats the sentence as a new request. With no echo
cancellation, `小鸭` inside the duck's own answer interrupts itself — listen to it on the robot before
deciding to turn this off. `--recording` never interrupts: the file is the only thing the ear can
hear.

`threads = 1` is measured: on the same 2.60 s recording the duck takes **0.51 s on one thread (RTF
0.20)**, 2.52 s on two, 3.97 s on four. The official C++ program runs `RTF 0.65` on the same model.

When it seems slow, `agentd listen --trace` (or `agentd wake --trace`) prints counters: how many
frames, how many accepts, how many decodes, and the milliseconds each took.

## Where a sentence ends

`silero_vad.onnx` (629 kB, from the same asr-models release) decides where a sentence starts and
where it ends. A volume threshold cannot do this: a room has a noise floor and a word can be quiet,
so breathing becomes a sentence and the tail of the name gets sent for transcription.

There are three rules:

| case | criterion | what happens |
| --- | --- | --- |
| the name is followed by words | ≥ 400 ms of speech after the hit | treated as a request: transcribe → one turn |
| only the name | < 400 ms after the hit, and no new sentence within 900 ms | answer `我在` and open the `follow_ms` window |
| a hit with no speech | no sentence detected inside the window | still answer `我在`: the hit itself is somebody saying the name |

The 1500 ms of audio before the hit is fed to the detector first: it only opens a segment when it
sees the start of speech, and feeding it from the middle of a word means it never sees one. The name
and the start of the sentence are both in that stretch, so the transcription is the whole of `小鸭，
往前走两步`. What is said inside the window is recorded separately, and counts as a sentence only
with 250 ms of speech in front of it.

A transcription ending in a conjunction such as `然后`, `因为` or `但是` is not the end of the
sentence: `listen` listens another 1.5 s and transcribes both parts together again. The criterion is
the `JOINING` table plus `ends_with`, not a semantic model.

`max_speech_ms` is the ceiling: however noisy the room, recording does not go on for ever.

## The two commands

```sh
# is this word in a recording? (a desktop test)
agentd wake samples/hello.wav

# really listen: hit → record a sentence → ASR → one turn → say it out of the speaker
agentd listen
agentd listen --once                      # one turn only
agentd listen --recording take.wav        # a recording instead of the microphone, one turn
agentd listen --vad ~/agentd/models/vad/silero_vad.onnx
agentd listen --panel http://127.0.0.1:8770 # take the sound from the panel's microphone, no ALSA
```

`listen` starts a fresh `arecord` on every hit, and again after it answers: nobody reads the pipe
while the model is thinking, and a device left open across that would hand the next turn the room
noise of the last one, or the duck's own answer.

`--panel` (or `[wake] panel` in the config) replaces the microphone with the browser: `listen`
subscribes to the panel's `GET /api/mic`, and the page pushes a 16 kHz mono block every 100 ms. The
simulated machine has no sound card, and with this the guard, the wake word, the answering and the
`[tts] play` push back to `/api/play` all work — the whole chain is there. On a device with no
browser, `--panel` costs two more network hops than `arecord`, so the real robot still uses ALSA.

## How to test it

```sh
cargo xtask wake-test --model ~/agentd/models/kws --keywords ~/agentd/models/kws/keywords.txt
```

It synthesises eight sentences with the ready-made TTS — four that should wake it (`小鸭`, `小鸭，往前
走两步`, `你好小鸭`, `小鸭小鸭`), three that should not (`你好，小青蛙`, `今天天气不错`, `往前走吧`),
and one homophone (`小丫，你来一下`, which should) — downsamples them to 16 kHz and asks `agentd wake`
about each. With `--socket` it also runs the most realistic one (`小鸭，往前走两步`) all the way
through: wake → transcribe → model → tools → answer, requiring that a tool really was called.

Against the simulator (safe: it really walks):

```sh
S=$(cargo xtask sim get state)
cargo xtask wake-test --model /tmp/kws-pc --keywords /tmp/kws-pc/keywords.txt \
    --socket "$S/duck.sock" --tof "$S/tofd.sock"
```

One wrong out of eight exits 1. 8/8 on synthetic samples; on the robot, `journalctl --user -u
agentd-listen` is the authority.

## The build target

The other features cross-compile with `aarch64-unknown-linux-musl` plus `rust-lld` into one file that
depends on nothing. `wake` cannot: sherpa-onnx is C++ and wants `libsherpa-onnx-c-api.so` and
`libonnxruntime.so` (41 MB together), both glibc. So `wake` goes to `aarch64-unknown-linux-gnu` with
`aarch64-linux-gnu-gcc`, and the board gains two `.so` files and a `~/agentd/lib`:

```
~/agentd/bin/agentd        rpath = $ORIGIN/../lib
~/agentd/lib/libsherpa-onnx-c-api.so
~/agentd/lib/libsherpa-onnx-cxx-api.so
~/agentd/lib/libonnxruntime.so
```

Without `wake` it is still static musl; with `wake` it is a gnu target plus two `.so` files.

## One user unit

```sh
cargo xtask service install            # the panel: agentd serve --web
cargo xtask service install listen     # the ear: agentd listen
```

`listen` running as a service has no stdin; every turn goes to the journal:
`journalctl --user -u agentd-listen -f`.

## What it does not do

- **It does not separate speech from noise**: the energy gate only decides whether a sentence has
  finished, and is not a VAD. To use this in a noisy place, add silero-vad first.
- **It cannot be interrupted**: the microphone is off while it talks (it is playing its own words),
  so a second call of the name waits for it to finish.
- **It is not in the panel**: the microphone button on the page is still the browser's own
  recognition, a separate path from this ear. Both paths end in the same turn at `/api/voice`, and
  the answers agree.
