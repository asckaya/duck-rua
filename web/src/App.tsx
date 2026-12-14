import { useCallback, useEffect, useRef, useState } from 'react';
import { callTool, chat, forget, getSkills, getSounds, getState, getStatus, getTof, heardStream, voice, type ChatEvent, type Shot, type Sound } from './api';
import { BodyFacts } from './BodyFacts';
import { Eyes } from './Eyes';
import { Hands } from './Hands';
import { DuckMark } from './icons';
import { MapView } from './MapView';
import { Settings } from './Settings';
import { Split } from './Split';
import { Talk } from './Talk';
import { TofView } from './TofView';
import { t as tx, useLocale, useT, type TFn } from './i18n';
import { DEFAULT_PREFS, usePrefs } from './store';
import { stamp, type Entry } from './entries';
import { useCamera } from './useCamera';
import { useMic } from './useMic';
import { usePoll } from './usePoll';
import { useRecorder } from './useRecorder';
import { useSpeaker } from './audio';
import { usePlayStream } from './useSpeaker';
import { useSpeechOutput } from './useSpeech';
import { useTeleop } from './useTeleop';
import { Button, Dot, Kbd, Num, Panel, cn, useMedia } from './ui';
import { MessageSquare, Settings2, X } from 'lucide-react';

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
  if (!on) return t('耳朵关着', 'Ears off');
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

/** One status cell in the rail. Colour is a verdict, so only a verdict gets a colour. */
function Readout({
  label,
  value,
  aside,
  tone = 'plain',
  wide,
  className,
}: {
  label: string;
  value: string;
  aside?: React.ReactNode;
  tone?: 'plain' | 'ok' | 'bad' | 'mute';
  wide?: boolean;
  className?: string;
}) {
  return (
    <div className={cn('flex min-w-0 flex-col justify-center px-3', wide && 'min-w-[7rem]', className)}>
      <span className="text-[9px] uppercase tracking-[0.16em] text-ink-3">{label}</span>
      <span className="flex min-w-0 items-baseline gap-1.5">
        <Num
          className={cn(
            'truncate text-[12px]',
            tone === 'plain' && 'text-ink',
            tone === 'ok' && 'text-reed',
            tone === 'bad' && 'text-rust',
            tone === 'mute' && 'text-ink-3',
          )}
        >
          {value}
        </Num>
        {aside ? <span className="truncate font-mono text-[9.5px] text-ink-3">{aside}</span> : null}
      </span>
    </div>
  );
}

export function App() {
  const t = useT();
  const active = useLocale();
  const { prefs, update, toggleSection } = usePrefs();
  const wide = useMedia('(min-width: 1180px)');
  const [drawer, setDrawer] = useState(false);
  const [sheet, setSheet] = useState(false);
  const [viewer, setViewer] = useState<{ src: string; alt: string } | null>(null);
  const [toast, setToast] = useState<{ text: string; bad: boolean } | null>(null);
  // The drawer starts below the rail, so STOP stays reachable while settings are open.
  const rail = useRef<HTMLElement>(null);
  const [railH, setRailH] = useState(60);

  useEffect(() => {
    document.documentElement.lang = active === 'en' ? 'en' : 'zh-CN';
  }, [active]);

  const status = usePoll(getStatus, 8000);
  const state = usePoll(getState, 1000);
  const skillsPoll = usePoll(getSkills, 5000);
  const soundsPoll = usePoll(getSounds, 15000);
  // 8×8 at 15 Hz is more than the eye can use; 5 Hz is enough to see a hand move and cheap
  // enough to leave the daemon alone.
  const tofPoll = usePoll(getTof, 200);
  const headCam = useCamera('/api/frame', 320);
  const simCam = useCamera('/api/view', 420);
  const teleop = useTeleop(wide && !drawer && !viewer && !sheet);
  const speaking = useSpeechOutput(prefs.tts);

  const [entries, setEntries] = useState<Entry[]>([]);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  const stream = useRef<AbortController | null>(null);
  const nextId = useRef(0);

  useEffect(() => {
    const element = rail.current;
    if (!element) return;
    const measure = () => setRailH(Math.round(element.getBoundingClientRect().height));
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    measure();
    return () => observer.disconnect();
  }, []);

  const observation = state.value?.observation ?? null;
  const info = status.value;
  const skills = skillsPoll.value ?? observation?.skills ?? [];
  const sounds = soundsPoll.value ?? [];

  const add = useCallback((entry: Entry) => {
    setEntries((list) => [...list.slice(-299), entry]);
  }, []);
  const id = () => {
    nextId.current += 1;
    return nextId.current;
  };

  const notify = (text: string, bad = false) => setToast({ text, bad });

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
          text: tx(
            '鸭子自己说的（{kb} kB，{s} s）',
            'Said by the duck itself ({kb} kB, {s} s)',
            { kb: (event.bytes / 1000).toFixed(0), s: (event.ms / 1000).toFixed(1) },
          ),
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

  const send = async (text: string) => {
    const clean = text.trim();
    if (!clean || busyRef.current) return;
    add({ id: id(), at: stamp(), kind: 'you', text: clean });
    busyRef.current = true;
    setBusy(true);
    const controller = new AbortController();
    stream.current = controller;

    try {
      await chat(clean, consume, controller.signal);
    } catch (caught) {
      if (!controller.signal.aborted) {
        add({ id: id(), at: stamp(), kind: 'note', text: reason(caught) });
      }
    } finally {
      busyRef.current = false;
      setBusy(false);
      stream.current = null;
      status.refresh();
      state.refresh();
    }
  };

  /** Upload one recording; the daemon transcribes it and answers like it would to typed text. */
  const sendVoice = async (recording: Blob) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    const controller = new AbortController();
    stream.current = controller;
    try {
      await voice(recording, consume, controller.signal);
    } catch (caught) {
      if (!controller.signal.aborted) {
        add({ id: id(), at: stamp(), kind: 'note', text: reason(caught) });
      }
    } finally {
      busyRef.current = false;
      setBusy(false);
      stream.current = null;
      status.refresh();
      state.refresh();
    }
  };

  const halt = async () => {
    stream.current?.abort();
    speaking.cancel();
    mouth.hush();
    clip.current?.pause();
    clip.current = null;
    try {
      const out = await callTool('stop', {});
      add({
        id: id(),
        at: stamp(),
        kind: 'result',
        name: 'stop',
        text: out.text,
        failed: out.failed,
        shots: out.shots,
        more: out.more,
      });
    } catch (caught) {
      add({ id: id(), at: stamp(), kind: 'note', text: reason(caught) });
    }
    state.refresh();
  };
  const haltRef = useRef(halt);
  haltRef.current = halt;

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
    state.refresh();
  };

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      if (viewer) {
        setViewer(null);
        return;
      }
      if (drawer) {
        setDrawer(false);
        return;
      }
      if (sheet) {
        setSheet(false);
        return;
      }
      void haltRef.current();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [viewer, drawer, sheet]);

  useEffect(() => {
    if (!toast) return;
    const timer = window.setTimeout(() => setToast(null), 2800);
    return () => window.clearTimeout(timer);
  }, [toast]);

  const gate = observation?.gate;
  const percent = observation?.percent ?? null;
  const arm = teleop.held.length > 0;

  const toastEl = (
    <div
      aria-live="polite"
      className={cn(
        'pointer-events-none fixed left-1/2 z-[80] -translate-x-1/2 rounded-lg border px-3 py-1.5 text-[12px]',
        'bg-panel/95 shadow-[0_10px_30px_-12px_rgb(0_0_0/0.9)] backdrop-blur transition-all duration-200',
        toast ? 'bottom-6 opacity-100' : '-bottom-10 opacity-0',
        toast?.bad ? 'border-rust/40 text-rust' : 'border-line text-ink',
      )}
      role="status"
    >
      {toast?.text ?? ''}
    </div>
  );

  const talk = (
    <Talk
      entries={entries}
      busy={busy}
      status={info}
      asr={info?.asr === true}
      recorder={recorder}
      ears={
        ears.supported
          ? {
              on: earsOn,
              line: earLine(t, earsOn, ears, ear, info?.ears),
              live: ears.state === 'listening' && (info?.ears ?? 0) > 0,
              toggle: toggleEars,
            }
          : null
      }
      onVoice={(recording) => void sendVoice(recording)}
      ttsSupported={speaking.supported}
      ttsOn={prefs.tts}
      onTts={() => update({ tts: !prefs.tts })}
      onSend={(text) => void send(text)}
      onStop={() => void halt()}
      onClear={() => {
        setEntries([]);
        // Emptying the page is the visible half. The transcript the model carries lives on the
        // server, and a "new conversation" that left it behind would answer the next question
        // with the last hour of context.
        void forget().catch(() => {
          add({
            id: id(),
            at: stamp(),
            kind: 'note',
            text: tx('这页清空了，但模型那边没清掉', 'This page is cleared; the model still remembers'),
          });
        });
      }}
      onExpand={(src, alt) => setViewer({ src, alt })}
    />
  );

  return (
    <div
      className="flex h-dvh flex-col overflow-hidden bg-void"
      style={{ '--rail-h': `${railH}px` } as React.CSSProperties}
    >
      <header
        ref={rail}
        className={cn(
          'relative z-[60] grid shrink-0 items-center border-b border-line bg-panel/80 backdrop-blur',
          'grid-cols-[minmax(0,1fr)_auto] sm:grid-cols-[auto_minmax(0,1fr)_auto] sm:items-stretch',
        )}
      >
        <div className="flex min-w-0 items-center gap-2.5 py-2 pl-3 pr-2">
          <DuckMark size={26} className="shrink-0 text-bill" />
          <div className="flex min-w-0 flex-col leading-none">
            <span className="text-[13px] font-medium tracking-[-0.01em] text-ink">microduck</span>
            <span className="mt-1 font-mono text-[9px] tracking-[0.1em] text-ink-3">
              agentd{info ? ` v${info.version}` : ''}
            </span>
          </div>
        </div>

        <div className="col-span-2 row-start-2 flex min-w-0 items-center overflow-x-auto border-t border-line-soft sm:col-span-1 sm:col-start-2 sm:row-start-1 sm:border-l sm:border-t-0">
          <Readout
            label={t('模型', 'Model')}
            value={
              info
                ? info.llm
                  ? (info.model.split(' via ')[0].split('/').pop() ?? info.model)
                  : t('没有模型', 'no model')
                : '—'
            }
            tone={info && !info.llm ? 'bad' : info ? 'plain' : 'mute'}
            className="hidden md:flex"
          />
          <Readout
            label={t('电', 'Power')}
            value={observation ? `${observation.volts.toFixed(2)} V` : '—'}
            aside={percent === null ? undefined : `${Math.round(percent)}%`}
            tone={percent !== null && percent < 20 ? 'bad' : 'plain'}
          />
          <Readout
            label={t('姿态', 'Pose')}
            value={observation ? observation.policy : '—'}
            aside={
              observation
                ? observation.fallen
                  ? t('摔倒', 'fallen')
                  : observation.sitting
                    ? t('坐着', 'sitting')
                    : observation.mode === observation.policy
                      ? undefined
                      : observation.mode
                : undefined
            }
            tone={observation?.fallen ? 'bad' : 'plain'}
            className="hidden sm:flex"
          />
          <Readout
            label={t('守卫', 'Guard')}
            value={
              gate
                ? gate.ok
                  ? t('可以动', 'clear')
                  : t('拦住 {why}', 'blocked {why}', { why: gate.why ?? '' })
                : state.error
                  ? t('连不上', 'unreachable')
                  : '—'
            }
            aside={gate?.ok ? undefined : <span className="hidden sm:inline">{gate?.hint}</span>}
            tone={gate ? (gate.ok ? 'ok' : 'bad') : state.error ? 'bad' : 'mute'}
            className="max-w-[11rem]"
          />
        </div>

        <div className="col-start-2 row-start-1 flex items-center gap-1.5 py-2 pl-1 pr-2 sm:col-start-3 sm:pr-3">
          <Button
            size="icon"
            variant="quiet"
            onClick={() => setDrawer(true)}
            aria-label={t('设置', 'Settings')}
            title={t('设置', 'Settings')}
          >
            <Settings2 size={16} />
          </Button>
          <button
            type="button"
            onClick={halt}
            title={t('立刻停车（Esc）', 'Stop now (Esc)')}
            className={cn(
              'inline-flex h-9 select-none items-center gap-1.5 rounded-lg border border-transparent px-3.5',
              'bg-rust text-[12px] font-semibold tracking-[0.1em] text-white',
              'transition-[filter,box-shadow] duration-150 hover:brightness-110 active:translate-y-px',
              arm && 'shadow-[0_0_0_2px] shadow-bill/60',
            )}
          >
            STOP
            <Kbd className="hidden sm:inline-flex">Esc</Kbd>
          </button>
        </div>
      </header>

      <main className="deck flex min-h-0 w-full">
        <div className="min-h-0 min-w-0 w-full flex-1 overflow-y-auto overflow-x-hidden overscroll-contain">
          <div className="mx-auto flex w-full max-w-[1500px] flex-col gap-2 p-2.5 pb-24">
            <Eyes
              head={headCam}
              sim={simCam}
              simEnabled={info?.view !== false}
              observation={observation}
              stateText={state.value?.text ?? null}
              headShare={prefs.head}
              onHeadShare={(head) => update({ head })}
              fit={prefs.headFit}
              onManualShare={() => update({ headFit: false })}
              onExpand={(src, alt) => setViewer({ src, alt })}
              dense={!wide}
            />

            <div className={cn('grid items-start gap-2', wide && 'grid-cols-2')}>
              <Panel
                stamp={t('距', 'Dist')}
                name={t('头部深度', 'Head depth')}
                meta={tofPoll.value?.sensor ? `${tofPoll.value.hz} Hz · ${tofPoll.value.sensor}` : '8×8'}
                aside={
                  gate ? <Dot tone={gate.ok ? 'ok' : 'bad'} /> : <Dot tone="idle" />
                }
              >
                <div className={cn('flex', wide ? 'flex-col' : 'flex-col sm:flex-row')}>
                  <div className={cn('min-w-0 shrink-0', wide ? 'mx-auto w-full max-w-[300px]' : 'sm:w-1/2')}>
                    <TofView tof={tofPoll.value} />
                  </div>
                  <BodyFacts
                    obs={observation}
                    className={cn('min-w-0 flex-1', !wide && 'border-t border-line-soft pt-2 sm:border-l sm:border-t-0 sm:pl-1')}
                  />
                </div>
              </Panel>

              <Panel
                stamp={t('足', 'Feet')}
                name={t('手脚', 'Hands')}
                meta={t('8 Hz · 松开即停', '8 Hz · release to stop')}
              >
                <Hands
                  observation={observation}
                  skills={skills}
                  sounds={sounds}
                  held={teleop.held}
                  press={teleop.press}
                  release={teleop.release}
                  onSkill={(skill) => void runTool('act', { skill })}
                  onSound={(sound: Sound) => void runTool(sound.name, sound.args)}
                  onWake={() => void runTool('settle', { state: 'wake' })}
                />
              </Panel>
            </div>

            <Panel
              stamp={t('图', 'Map')}
              name={t('里程计', 'Odometry')}
              meta={t('1 格 = 1 m', 'one square = 1 m')}
              className="overflow-hidden"
              bodyClassName="overflow-hidden"
            >
              <div style={{ height: wide ? prefs.mapH : 190 }}>
                <MapView observation={observation} />
              </div>
            </Panel>

            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-1 pb-1 font-mono text-[9.5px] text-ink-3">
              <span>{prefs.closed.eyes ? t('所见已收起', 'eyes collapsed') : t('所见开着', 'eyes open')}</span>
              <button type="button" className="hover:text-ink-2" onClick={() => toggleSection('tof')}>
                {prefs.closed.tof ? t('展开深度', 'show depth') : t('收起深度', 'hide depth')}
              </button>
              <button type="button" className="hover:text-ink-2" onClick={() => toggleSection('map')}>
                {prefs.closed.map ? t('展开里程计', 'show odometry') : t('收起里程计', 'hide odometry')}
              </button>
              <span className="ml-auto">
                {t('帧 {frame} · 观测 {seen} s', 'frame {frame} · seen {seen} s', {
                  frame: observation?.frame ?? '—',
                  seen: observation ? (observation.t / 1e9).toFixed(1) : '—',
                })}
              </span>
            </div>
          </div>
        </div>

        {wide && (
          <>
            <Split
              axis="x"
              unit="px"
              value={prefs.rail}
              min={300}
              max={620}
              initial={DEFAULT_PREFS.rail}
              invert
              label={t('所见与说话栏的分隔', 'Divider between the eyes and the talk column')}
              onChange={(value) => update({ rail: value })}
            />
            <aside
              className="flex min-h-0 shrink-0 flex-col border-l border-line bg-panel"
              style={{ width: prefs.rail }}
              aria-label={t('说话', 'Talk')}
            >
              {talk}
            </aside>
          </>
        )}
      </main>

      {!wide && (
        <>
          <button
            type="button"
            onClick={() => setSheet(true)}
            className={cn(
              'fixed bottom-4 right-4 z-30 inline-flex h-12 items-center gap-2 rounded-full px-4',
              'border border-line bg-panel text-ink shadow-[0_16px_40px_-16px_rgb(0_0_0/0.9)]',
              'transition-transform duration-150 active:scale-95',
            )}
            aria-label={t('打开对话', 'Open the conversation')}
          >
            <MessageSquare size={18} />
            <span className="text-[12px]">{t('说话', 'Talk')}</span>
            {entries.length > 0 && (
              <span className="rounded-full bg-pond/20 px-1.5 font-mono text-[9.5px] text-pond">
                {entries.length}
              </span>
            )}
          </button>

          <div
            className={cn(
              'fixed inset-0 z-40 bg-void/70 backdrop-blur-[2px] transition-opacity duration-200',
              sheet ? 'opacity-100' : 'pointer-events-none opacity-0',
            )}
            onClick={() => setSheet(false)}
            aria-hidden="true"
          />
          <div
            className={cn(
              'fixed inset-x-0 bottom-0 z-50 flex h-[88dvh] flex-col rounded-t-2xl border-t border-line bg-panel',
              'transition-transform duration-250 ease-out',
              sheet ? 'translate-y-0' : 'pointer-events-none translate-y-full',
            )}
            role="dialog"
            aria-modal="true"
            aria-label={t('说话', 'Talk')}
            inert={!sheet}
          >
            <div className="flex justify-center py-1.5">
              <span aria-hidden="true" className="h-1 w-10 rounded-full bg-line" />
            </div>
            <Button
              size="icon"
              variant="quiet"
              className="absolute right-2 top-2"
              onClick={() => setSheet(false)}
              aria-label={t('收起对话', 'Collapse the conversation')}
            >
              <X size={16} />
            </Button>
            {talk}
          </div>
        </>
      )}

      <Settings
        open={drawer}
        onClose={() => setDrawer(false)}
        notify={notify}
        onSaved={() => {
          status.refresh();
          skillsPoll.refresh();
          soundsPoll.refresh();
        }}
      />

      {viewer && (
        <div
          className="fixed inset-0 z-[70] grid place-items-center bg-void/95 p-4 backdrop-blur"
          role="dialog"
          aria-modal="true"
          aria-label={viewer.alt}
          onClick={() => setViewer(null)}
        >
          <button
            type="button"
            className="absolute right-4 top-4 grid size-9 place-items-center rounded-full border border-line bg-panel text-ink-2 hover:text-ink"
            onClick={() => setViewer(null)}
            aria-label={t('关闭', 'Close')}
            autoFocus
          >
            <X size={16} />
          </button>
          <img
            src={viewer.src}
            alt={viewer.alt}
            className="max-h-full max-w-full rounded-lg object-contain"
            onClick={(event) => event.stopPropagation()}
          />
        </div>
      )}

      {toastEl}
    </div>
  );
}
