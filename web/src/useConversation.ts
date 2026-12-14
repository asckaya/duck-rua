import { useCallback, useEffect, useRef, useState } from 'react';
import { callTool, chat, forget, heardStream, voice, type ChatEvent, type Shot, type Status } from './api';
import { t as tx, useT, type TFn } from './i18n';
import { stamp, type Entry } from './entries';
import { useMic } from './useMic';
import { useRecorder } from './useRecorder';
import { useSpeaker } from './audio';
import { usePlayStream } from './useSpeaker';
import { useSpeechOutput } from './useSpeech';
const reason = (caught: unknown) => (caught instanceof Error ? caught.message : String(caught));

/** What the ear session is doing, for the one line above the keyboard. */
type Ear = { stage: 'quiet' | 'word' | 'transcribing' | 'thinking' | 'speaking'; word: string | null };
const QUIET: Ear = { stage: 'quiet', word: null };

/** One line, in the panel's words, for a session that is a stream rather than a turn. */
function earLine(
  t: TFn,
  on: boolean,
  mic: ReturnType<typeof useMic>,
  ear: Ear,
  /** Processes reading `/api/mic`. Undefined on a daemon that does not report it. */
  listeners: number | undefined,
): string {
  if (!on) return t('持续聆听已关闭', 'Listening off');
  if (mic.state === 'error') return mic.error ?? t('麦克风出错了', 'The microphone failed');
  if (mic.state === 'asking') return t('等麦克风…', 'Waiting for the microphone…');
  if (mic.state !== 'listening') return t('页面没开麦克风', 'This page has not opened the microphone');
  // The window is open and nobody is on the other side of it: uploaded audio goes nowhere unless
  // a `listen` face is reading the same channel. Saying "listening" here would be a lie.
  if (listeners === 0) return t('没有程序在听', 'Nothing is listening');
  switch (ear.stage) {
    case 'word':
      return t('听见了「{word}」', 'Heard “{word}”', { word: ear.word ?? '' });
    case 'transcribing':
      return t('转写中', 'Transcribing');
    case 'thinking':
      return t('思考中', 'Thinking');
    case 'speaking':
      return t('说话中', 'Speaking');
    default:
      return t('静听', 'Listening');
  }
}

export function useConversation(
  info: Status | null,
  tts: boolean,
  refreshState: () => void,
  refreshStatus: () => void,
) {
  const t = useT();
  const speaking = useSpeechOutput(tts);
  const [entries, setEntries] = useState<Entry[]>([]);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const stream = useRef<AbortController | null>(null);
  const nextId = useRef(0);

  const add = useCallback((entry: Entry) => {
    setEntries((list) => [...list.slice(-299), entry]);
  }, []);
  const id = () => {
    nextId.current += 1;
    return nextId.current;
  };

  const recorder = useRecorder();
  const mouth = useSpeaker();
  // The duck's own mouth and ears, both open for the whole session: `/api/play` is its speaker,
  // `/api/mic` is this page's microphone, and the ear's answers arrive on `/api/heard`.
  const play = usePlayStream();
  const ears = useMic(play.sounding);
  // Hold-to-talk uploads its take to `/api/voice`, so the live ear session must not hear it too:
  // the same sentence would arrive twice and the duck would answer itself.
  useEffect(() => {
    ears.setMuted(recorder.phase !== 'idle');
  }, [ears.setMuted, recorder.phase]);
  const [ear, setEar] = useState<Ear>(QUIET);
  /** The last line the ear session put in the transcript as the duck, to fold `say` and `reply`. */
  const ducked = useRef<string | null>(null);
  const clip = useRef<HTMLAudioElement | null>(null);

  /** Play a clip the daemon synthesised. The page never renders audio; it just lets it out. */
  const playClip = useCallback((mime: string, b64: string) => {
    try {
      clip.current?.pause();
      const audio = new Audio(`data:${mime};base64,${b64}`);
      clip.current = audio;
      void audio.play().catch(() => {
        // Autoplay refusal, or a codec this browser does not have: the words are on screen.
      });
    } catch {
      // A malformed clip is not worth a toast; the transcript still says what was said.
    }
  }, []);

  /** One place where a streaming event becomes an entry, for both chat and voice. */
  const consume = useCallback(
    (event: ChatEvent) => {
      if (event.kind === 'heard') {
        add({ id: id(), at: stamp(), kind: 'heard', text: event.text, language: event.language });
      } else if (event.kind === 'tool') {
        add({ id: id(), at: stamp(), kind: 'call', name: event.name, args: event.args });
      } else if (event.kind === 'result') {
        const shots = Array.isArray(event.images) ? (event.images as Shot[]) : [];
        const reported = typeof event.images === 'number' ? event.images : shots.length;
        add({
          id: id(),
          at: stamp(),
          kind: 'result',
          name: event.name,
          text: event.text,
          failed: event.failed === true,
          shots,
          more: Math.max(0, reported - shots.length),
        });
      } else if (event.kind === 'reply') {
        // Typed chat is read, not heard. Speech happens when somebody talks to the duck or when
        // the model picks `speak`, and in both cases the audio is its own frame (`speak` for the
        // page, `spoke` for a robot that said it itself).
        add({ id: id(), at: stamp(), kind: 'duck', text: event.text });
      } else if (event.kind === 'spoke') {
        add({
          id: id(),
          at: stamp(),
          kind: 'note',
          text: tx('鸭子自己说的（{kb} kB，{s} s）', 'Said by the duck itself ({kb} kB, {s} s)', {
            kb: (event.bytes / 1000).toFixed(0),
            s: (event.ms / 1000).toFixed(1),
          }),
        });
      } else if (event.kind === 'audio') {
        playClip(event.mime, event.b64);
      } else if (event.kind === 'speak') {
        // A voice turn answered on a robot with no speaker of its own: the sentence comes here
        // and the page plays it as it lands. Typed chat never arrives this way.
        mouth.say(event.text);
      } else if (event.kind === 'notice' || event.kind === 'failure') {
        add({ id: id(), at: stamp(), kind: 'note', text: event.text });
      }
    },
    // `add` is stable; the rest is read at the moment the frame lands.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [add, playClip, mouth.say],
  );

  // While this page is uploading to the daemon's ears, it also reads what they make of it. One
  // stream for the whole session is the same shape as the microphone request: a word, a segment,
  // a sentence, an answer.
  useEffect(() => {
    if (ears.state !== 'listening') {
      setEar(QUIET);
      return;
    }
    const control = new AbortController();
    setEar(QUIET);
    ducked.current = null;
    void heardStream((event) => {
      if (event.kind === 'word') {
        setEar({ stage: 'word', word: event.word });
      } else if (event.kind === 'segment') {
        // The segment closed and the ear is working on it: the word in hand is about to be
        // replaced by a sentence, and saying the word again would stutter.
        setEar({ stage: 'transcribing', word: null });
      } else if (event.kind === 'heard') {
        add({ id: id(), at: stamp(), kind: 'you', text: event.text });
        setEar({ stage: 'thinking', word: null });
      } else if (event.kind === 'say' || event.kind === 'reply') {
        // One turn can carry both: `say` is the line the duck is about to utter and `reply` is the
        // sentence behind it. The same text twice is one line in the transcript.
        if (ducked.current !== event.text) {
          ducked.current = event.text;
          add({ id: id(), at: stamp(), kind: 'duck', text: event.text });
        }
        setEar({ stage: 'speaking', word: null });
      } else if (event.kind === 'failure') {
        add({ id: id(), at: stamp(), kind: 'note', text: event.text });
      } else if (event.kind === 'closed') {
        // The daemon ended the ear session itself; the switch would be lying if it stayed on.
        add({
          id: id(),
          at: stamp(),
          kind: 'note',
          text: tx('耳朵的流结束了：{why}', 'The ear stream ended: {why}', { why: event.why }),
        });
        ears.stop();
      }
    }, control.signal)
      .catch((caught: unknown) => {
        if (control.signal.aborted) return;
        // The stream is the session. A daemon that closed it says so once, and the button stays
        // on so a second try does not need a second click.
        add({
          id: id(),
          at: stamp(),
          kind: 'note',
          text: tx('耳朵的流断了：{why}', 'The ear stream broke: {why}', { why: reason(caught) }),
        });
      })
      .finally(() => {
        if (!control.signal.aborted) setEar(QUIET);
      });
    return () => control.abort();
  }, [add, ears.state, ears.stop]);

  const earsOn = ears.state === 'listening' || ears.state === 'asking';
  const toggleEars = () => {
    if (earsOn) ears.stop();
    else void ears.start();
  };

  async function send(input: string | Blob) {
    if (busyRef.current) return;
    if (typeof input === 'string') {
      input = input.trim();
      if (!input) return;
      add({ id: id(), at: stamp(), kind: 'you', text: input });
    }
    busyRef.current = true;
    setBusy(true);
    const controller = new AbortController();
    stream.current = controller;

    try {
      if (typeof input === 'string')
        await chat(
          input,
          (event) => {
            consume(event);
            if (event.kind === 'reply') speaking.speak(event.text);
          },
          controller.signal,
        );
      else await voice(input, consume, controller.signal);
    } catch (caught) {
      if (!controller.signal.aborted) {
        add({ id: id(), at: stamp(), kind: 'note', text: reason(caught) });
      }
    } finally {
      busyRef.current = false;
      setBusy(false);
      stream.current = null;
      refreshStatus();
      refreshState();
    }
  }

  const runTool = async (name: string, args: unknown) => {
    try {
      const out = await callTool(name, args);
      add({
        id: id(),
        at: stamp(),
        kind: 'result',
        name,
        text: out.text,
        failed: out.failed,
        shots: out.shots,
        more: out.more,
      });
    } catch (caught) {
      add({ id: id(), at: stamp(), kind: 'note', text: reason(caught) });
    }
    refreshState();
  };

  const halt = async () => {
    stream.current?.abort();
    speaking.cancel();
    mouth.hush();
    clip.current?.pause();
    clip.current = null;
    await runTool('stop', {});
  };

  const clear = () => {
    setEntries([]);
    void forget().catch(() => {
      add({
        id: id(),
        at: stamp(),
        kind: 'note',
        text: tx('页面已清空，模型仍保留对话', 'Page cleared, but the model still remembers this conversation'),
      });
    });
  };

  const earsControl = ears.supported
    ? {
        on: earsOn,
        line: earLine(t, earsOn, ears, ear, info?.ears),
        live: ears.state === 'listening' && (info?.ears ?? 0) > 0,
        toggle: toggleEars,
      }
    : null;

  return {
    entries,
    busy,
    recorder,
    ears: earsControl,
    send,
    clear,
    halt,
    runTool,
    ttsSupported: speaking.supported,
  };
}
