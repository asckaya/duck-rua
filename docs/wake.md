# Wake words

> **English** · [中文](zh-CN/wake.md)

A keyword spotter listens for the duck's name; a hit opens a window, ASR transcribes, the model
answers, the speaker talks. Example name: `小鸭`.

```
microphone → arecord 16 kHz → Ears (KWS) → hit → record → ASR → model → tools → speaker
```

## Keyword file

One pinyin syllable run per line, `@` followed by the label reported on a hit:

```
x iǎo y ā @小鸭
```

`tokens.txt` lists initials and finals. A syllable missing from the vocabulary can never match,
silently. Homophones wake it too; the sound is the condition, not the character.

To change the name: edit `deploy/wake-keywords.txt` (deployed:
`~/agentd/models/kws/keywords.txt`), run `cargo xtask wake-test`, restart.

## Models

`~/agentd/models/kws/`: `encoder.onnx` (4.6 MB), `decoder.onnx`, `joiner.onnx`, `tokens.txt`.
From k2-fsa `sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01` (Apache-2.0). The archive's
`test_wavs/` are negative samples.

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

`threshold`: below 0.2 conversation triggers it, above 0.4 it misses; 0.25 was measured on the duck.
`greeting` is what it says when only the name is called; `follow_ms` is the open window afterwards.
`barge_in` lets speech interrupt playback (no echo cancellation: its own answer can interrupt it).

`threads = 1` measured best: 0.51 s on a 2.60 s recording (RTF 0.20), 2.52 s on two threads.

## Sentence boundaries

`silero_vad.onnx` (629 kB) decides where speech starts and ends.

| case | criterion | action |
|---|---|---|
| name then words | ≥ 400 ms speech after hit | one turn |
| name only | no new sentence within 900 ms | say `我在`, open `follow_ms` |
| hit, no speech | nothing in window | say `我在` |

1500 ms of pre-roll is fed to the detector first, so the transcription includes the name.
A transcript ending in `然后`/`因为`/`但是` (the `JOINING` table) waits 1.5 s and retranscribes the
whole sentence. `max_speech_ms` caps recording.

## Commands

```sh
agentd wake samples/hello.wav            # does this recording contain the name?
agentd listen                            # hit → sentence → one turn → speak
agentd listen --once
agentd listen --recording take.wav
agentd listen --panel http://127.0.0.1:8770   # microphone from the page, no ALSA
```

`listen` starts a fresh `arecord` per hit, so no pipe carries stale room noise into the next turn.

## Testing

```sh
cargo xtask wake-test --model ~/agentd/models/kws --keywords ~/agentd/models/kws/keywords.txt
```

Eight synthesised sentences: four should wake, three should not, one homophone should. One wrong
exits 1. On the duck: `journalctl --user -u agentd-listen`.

## Build

`wake` needs sherpa-onnx and onnxruntime (glibc), so it targets `aarch64-unknown-linux-gnu` with
`aarch64-linux-gnu-gcc` and ships two `.so` files in `~/agentd/lib` (rpath `$ORIGIN/../lib`). Other
features stay static musl.

## Service

```sh
cargo xtask service install          # serve --web
cargo xtask service install listen   # the ear
journalctl --user -u agentd-listen -f
```
