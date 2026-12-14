import { useEffect, useRef, useState } from 'react';
import type { Status } from './api';
import { shotUrl, type Entry } from './entries';
import { useT } from './i18n';
import { Mark, Waveform } from './icons';
import { Button, Dot, IconButton, Kbd, Num, cn } from './ui';
import { useDictation } from './useSpeech';
import type { useRecorder } from './useRecorder';
import {
  MessageCircle,
  ArrowUpRight,
  CornerDownRight,
  ImageIcon,
  Send,
  Square,
  Terminal,
  Trash2,
  Volume2,
  VolumeX,
} from 'lucide-react';

/** The three things worth trying first, in the panel's language. */
const EXAMPLES: Array<[string, string]> = [
  ['往前走半米', 'go forward half a metre'],
  ['去一米外看看', 'go and look a metre away'],
  ['转过来对着我', 'turn around and face me'],
];

type Props = {
  entries: Entry[];
  busy: boolean;
  status: Status | null;
  asr: boolean;
  recorder: ReturnType<typeof useRecorder>;
  /** A live ear session, when the daemon has one; `null` hides the row entirely. */
  ears: { on: boolean; line: string; live: boolean; toggle: () => void } | null;
  onVoice: (recording: Blob) => void;
  ttsSupported: boolean;
  ttsOn: boolean;
  onTts: () => void;
  onSend: (text: string) => void;
  onStop: () => void;
  onClear: () => void;
  onExpand: (src: string, alt: string) => void;
};

/** One transcript line. The duck and you are two bubbles; the machinery is hairlines. */
function Line({ entry, onExpand }: { entry: Entry; onExpand: Props['onExpand'] }) {
  const t = useT();
  if (entry.kind === 'note') {
    return <div className="px-2 py-0.5 text-center text-xs leading-relaxed text-ink-3">{entry.text}</div>;
  }

  if (entry.kind === 'call') {
    return (
      <div className="flex items-start gap-1.5 px-1 font-mono text-[10px] leading-5 text-ink-3">
        <CornerDownRight size={11} className="mt-1 shrink-0 text-line" />
        <span className="truncate text-ink-2">{entry.name}</span>
        <span className="truncate opacity-70">{entry.args ? JSON.stringify(entry.args) : ''}</span>
      </div>
    );
  }

  if (entry.kind === 'result') {
    return (
      <div
        className={cn(
          'mx-1 overflow-hidden rounded-lg border',
          entry.failed ? 'border-rust/35' : 'border-line-soft',
        )}
      >
        <div className="flex items-center gap-1.5 border-b border-line-soft bg-raise/50 px-2 py-1">
          <Terminal size={10} className={entry.failed ? 'text-rust' : 'text-ink-3'} />
          <span className="font-mono text-[10px] text-ink-2">{entry.name}</span>
          {entry.failed ? <span className="text-[11px] text-rust">failed</span> : null}
        </div>
        <pre className="whitespace-pre-wrap break-words px-2 py-1.5 font-mono text-[10.5px] leading-[1.55] text-ink-2">
          {entry.text}
        </pre>
        {entry.shots.length > 0 && (
          <div className="grid grid-cols-2 gap-1 p-1">
            {entry.shots.map((shot, index) => (
              <button
                key={index}
                type="button"
                className="group relative overflow-hidden rounded-md border border-line-soft"
                onClick={() => onExpand(shotUrl(shot), `${entry.name} ${index + 1}`)}
              >
                <img
                  src={shotUrl(shot)}
                  alt=""
                  className="h-24 w-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
                />
              </button>
            ))}
          </div>
        )}
        {entry.more > 0 && (
          <div className="flex items-center gap-1 px-2 pb-1.5 text-[11px] text-ink-3">
            <ImageIcon size={9} /> {t('还有 {n} 张没取', '{n} more not fetched', { n: entry.more })}
          </div>
        )}
      </div>
    );
  }

  const mine = entry.kind === 'you';
  const heard = entry.kind === 'heard';
  return (
    <div className={cn('flex gap-2 px-1', mine && 'flex-row-reverse')}>
      <span
        className={cn(
          'mt-1 grid size-5 shrink-0 place-items-center rounded-full border',
          mine ? 'border-pond/30 bg-pond/10 text-pond' : 'border-line bg-raise text-ink-3',
        )}
        aria-hidden="true"
      >
        {mine ? <span className="size-1.5 rounded-full bg-pond" /> : <Mark size={13} className="text-pond" />}
      </span>
      <div className={cn('min-w-0 max-w-[calc(100%-1.75rem)]', mine && 'text-right')}>
        <div
          className={cn(
            'inline-block rounded-xl border px-2.5 py-1.5 text-left text-sm leading-[1.6]',
            mine && 'rounded-tr-sm border-pond/25 bg-pond/10 text-ink',
            heard && 'rounded-tl-sm border-line-soft bg-raise/40 italic text-ink-2',
            !mine && !heard && 'rounded-tl-sm border-line bg-raise text-ink',
          )}
        >
          {entry.text}
        </div>
        <div
          className="mt-0.5 flex items-center gap-1.5 text-[11px] tracking-wide text-ink-3"
          style={{ justifyContent: mine ? 'flex-end' : 'flex-start' }}
        >
          <span>{entry.at}</span>
          {heard ? <span>· {t('耳朵', 'ears')}</span> : null}
        </div>
      </div>
    </div>
  );
}

export function Talk({
  entries,
  busy,
  status,
  asr,
  recorder,
  ears,
  onVoice,
  ttsSupported,
  ttsOn,
  onTts,
  onSend,
  onStop,
  onClear,
  onExpand,
}: Props) {
  const t = useT();
  const [draft, setDraft] = useState('');
  const list = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLTextAreaElement>(null);
  const dictation = useDictation((text) => {
    if (text.trim()) onSend(text);
  });

  const hold = asr && recorder.supported;
  /** A press that opened the permission dialog is not a recording: release must be ignored. */
  const released = useRef(true);

  useEffect(() => {
    const element = list.current;
    if (!element) return;
    const near = element.scrollHeight - element.scrollTop - element.clientHeight < 48;
    if (near) element.scrollTop = element.scrollHeight;
  }, [entries, busy]);

  useEffect(() => {
    const element = box.current;
    if (!element) return;
    element.style.height = '0px';
    element.style.height = `${Math.min(element.scrollHeight, 148)}px`;
  }, [draft]);

  const submit = () => {
    const text = draft.trim();
    if (!text) return;
    setDraft('');
    onSend(text);
  };

  const beginHold = () => {
    released.current = false;
    void recorder.begin();
  };
  const endHold = () => {
    if (released.current) return;
    released.current = true;
    recorder.finish().then((blob) => {
      if (blob) onVoice(blob);
    });
  };

  const hint = recorder.error
    ? recorder.error
    : recorder.phase === 'recording'
      ? t('正在录 {s} s · 松手发送', 'recording {s} s · release to send', {
          s: recorder.seconds.toFixed(1),
        })
      : recorder.phase === 'starting'
        ? t('等麦克风…', 'waiting for the microphone…')
        : recorder.quiet
          ? t('没听见声音，松手就丢弃', 'heard nothing; releasing discards it')
          : dictation.error
            ? dictation.error
            : dictation.listening
              ? dictation.interim || t('在听…', 'listening…')
              : hold
                ? t('按住麦克风说话', 'Hold the mic to talk')
                : dictation.supported
                  ? t('点击麦克风开始听写', 'Click the mic to dictate')
                  : t('当前浏览器仅支持文字输入', 'Text input only');

  return (
    <section className="flex min-h-0 flex-1 flex-col" aria-label={t('对话', 'Conversation')}>
      <div className="flex h-12 shrink-0 items-center gap-2 border-b border-line-soft px-4">
        <MessageCircle size={18} />
        <h2 className="text-[14px] font-medium">{t('对话', 'Chat')}</h2>
        <Dot tone={busy ? 'ok' : 'idle'} pulse={busy} />
        <span className="text-[11px] text-ink-3">{busy ? t('在想', 'thinking') : t('待命', 'idle')}</span>
        <div className="ml-auto flex items-center gap-0.5 [[role=dialog]_&]:mr-8">
          <IconButton
            label={ttsOn ? t('关掉朗读', 'stop reading answers') : t('朗读回答', 'read answers aloud')}
            onClick={onTts}
            disabled={!ttsSupported}
            active={ttsSupported && ttsOn}
            title={
              ttsSupported
                ? t('用这台设备的声音念出回答', 'read answers with this device’s voice')
                : t('这个浏览器没有朗读', 'this browser cannot speak')
            }
          >
            {ttsOn ? <Volume2 size={14} /> : <VolumeX size={14} />}
          </IconButton>
          <IconButton
            label={t('清空对话', 'clear the conversation')}
            title={t('清空这页，也让模型忘掉上下文', 'clear this page and forget the context too')}
            onClick={() => {
              if (entries.length > 0) onClear();
            }}
            disabled={entries.length === 0}
          >
            <Trash2 size={14} />
          </IconButton>
        </div>
      </div>

      <div ref={list} className="min-h-0 flex-1 overflow-y-auto overscroll-contain py-3">
        {entries.length === 0 ? (
          <div className="flex min-h-full flex-col items-center justify-center gap-2 px-6 text-center">
            <div className="text-pond">
              <Waveform />
            </div>
            <h3 className="mt-2 text-[19px] font-medium tracking-tight">
              {t('与 MicroDuck 对话', 'Talk to MicroDuck')}
            </h3>
            <p className="text-[13px] text-ink-3">
              {t('用文字或语音下达指令', 'Send instructions by text or voice')}
            </p>
            <div className="mt-4 grid w-full max-w-64 gap-2">
              {EXAMPLES.map(([example, english]) => (
                <button
                  key={example}
                  type="button"
                  onClick={() => onSend(t(example, english))}
                  className="flex h-11 items-center justify-between rounded-lg border border-line px-4 text-[13px] hover:bg-raise text-ink-2 transition-colors hover:border-pond/40 hover:text-ink"
                >
                  {t(example, english)} <ArrowUpRight size={15} className="text-ink-3" />
                </button>
              ))}
            </div>
          </div>
        ) : (
          <div className="flex flex-col gap-2.5">
            {entries.map((entry) => (
              <Line key={entry.id} entry={entry} onExpand={onExpand} />
            ))}
            {busy && (
              <div className="flex items-center gap-1.5 px-2 font-mono text-[10px] text-ink-3">
                <span className="flex gap-0.5">
                  {[0, 1, 2].map((index) => (
                    <span
                      key={index}
                      className="size-1 animate-pulse rounded-full bg-bill/80"
                      style={{ animationDelay: `${index * 160}ms` }}
                    />
                  ))}
                </span>
                {t('在想', 'thinking')}
              </div>
            )}
          </div>
        )}
      </div>

      <div className="shrink-0 px-4 pb-[max(0.5rem,env(safe-area-inset-bottom))] pt-2">
        {ears && (
          <div className="mb-1.5 flex items-center gap-2 px-0.5">
            <button
              type="button"
              role="switch"
              aria-checked={ears.on}
              onClick={ears.toggle}
              className={cn(
                'relative inline-flex h-[18px] w-8 shrink-0 items-center rounded-full border transition-colors duration-200',
                ears.on ? 'border-reed/50 bg-reed/25' : 'border-line bg-raise',
              )}
              title={
                ears.on
                  ? t('关掉耳朵', 'turn the ears off')
                  : t(
                      '把耳朵打开：上传给面板的 listen 进程去听',
                      'turn the ears on: upload audio for a listening `listen` process',
                    )
              }
            >
              <span
                className={cn(
                  'absolute size-3 rounded-full transition-transform duration-200',
                  ears.on ? 'translate-x-4 bg-reed' : 'translate-x-0.5 bg-ink-3',
                )}
              />
            </button>
            <span className="truncate text-xs text-ink-3">{ears.line}</span>
            {ears.live && <span className="ml-auto size-1.5 shrink-0 animate-pulse rounded-full bg-reed" />}
          </div>
        )}

        <div
          className={cn(
            'rounded-xl border bg-raise/50 transition-colors duration-150',
            recorder.phase === 'recording' ? 'border-rust/50' : 'border-line focus-within:border-pond/45',
          )}
        >
          <textarea
            ref={box}
            rows={1}
            value={draft}
            placeholder={
              busy ? t('等它说完…', 'wait for the duck to finish…') : t('输入指令…', 'ask it to do something')
            }
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
                event.preventDefault();
                submit();
              }
              if (event.key === 'Escape') {
                event.preventDefault();
                dictation.stop();
                if (busy) {
                  event.stopPropagation();
                  onStop();
                }
              }
            }}
            className="max-h-[148px] w-full resize-none bg-transparent px-3 pb-1 pt-2.5 text-sm leading-[1.55] text-ink outline-none placeholder:text-ink-3"
            aria-label={t('对鸭子说', 'Say something to the duck')}
          />
          <div className="flex items-center gap-1 px-1.5 pb-1.5">
            <span className="min-w-0 flex-1 truncate pl-1.5 text-[11px] text-ink-3">{hint}</span>
            {status && !status.llm ? (
              <span className="hidden shrink-0 text-[11px] text-rust sm:inline">{t('没有模型', 'no model')}</span>
            ) : null}
            {busy ? (
              <Button
                size="icon"
                variant="danger"
                onClick={onStop}
                title={t('打断（Esc）', 'interrupt (Esc)')}
                aria-label={t('打断', 'interrupt')}
              >
                <Square size={12} className="fill-current" />
              </Button>
            ) : null}
            {!busy && !hold && dictation.supported ? (
              <Button
                size="icon"
                variant="ghost"
                live={dictation.listening}
                onClick={dictation.toggle}
                title={t(
                  '浏览器听写：点一下开始，再点一下结束',
                  'browser dictation: press once to start, again to stop',
                )}
                aria-label={t('浏览器听写', 'browser dictation')}
              >
                <MicGlyph live={dictation.listening} />
              </Button>
            ) : null}
            {hold && (
              <button
                type="button"
                onPointerDown={(event) => {
                  event.currentTarget.setPointerCapture(event.pointerId);
                  if (hold) beginHold();
                }}
                onPointerUp={() => hold && endHold()}
                onPointerCancel={() => hold && endHold()}
                onKeyDown={(event) => {
                  if (!hold) return;
                  if (event.key === ' ' || event.key === 'Enter') {
                    event.preventDefault();
                    beginHold();
                  }
                }}
                onKeyUp={(event) => {
                  if (!hold) return;
                  if (event.key === ' ' || event.key === 'Enter') {
                    event.preventDefault();
                    endHold();
                  }
                }}
                onContextMenu={(event) => event.preventDefault()}
                title={t('按住说话，松手发送', 'hold to talk, release to send')}
                aria-label={t('按住说话', 'hold to talk')}
                className={cn(
                  'grid size-7 select-none place-items-center rounded-lg border transition-colors duration-150',
                  recorder.phase === 'recording'
                    ? 'border-rust/50 bg-rust/20 text-rust'
                    : 'border-line bg-raise text-ink-2 hover:text-ink',
                )}
              >
                <MicGlyph live={recorder.phase === 'recording'} />
              </button>
            )}
            <Button
              size="icon"
              variant="accent"
              onClick={submit}
              disabled={!draft.trim() || busy}
              aria-label={t('发送', 'send')}
            >
              <Send size={16} />
            </Button>
          </div>
        </div>

        <div className="mt-1.5 hidden items-center gap-1 px-1 text-[11px] text-ink-3 sm:flex">
          <Kbd>↵</Kbd> {t('发送', 'send')}
          <span className="opacity-40">·</span>
          <Kbd>⇧↵</Kbd> {t('换行', 'new line')}
          <span className="opacity-40">·</span>
          <Kbd>Esc</Kbd> {t('停', 'stop')}
          {recorder.phase === 'recording' && (
            <Num className="ml-auto text-rust">{recorder.seconds.toFixed(1)}s</Num>
          )}
        </div>
      </div>
    </section>
  );
}

function MicGlyph({ live }: { live: boolean }) {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 16 16"
      fill="none"
      aria-hidden="true"
      className={live ? 'text-current' : ''}
    >
      <rect x="6" y="1.5" width="4" height="8.5" rx="2" stroke="currentColor" strokeWidth="1.2" />
      <path d="M3.5 7.5a4.5 4.5 0 0 0 9 0" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
      <path d="M8 12v2.5" stroke="currentColor" strokeWidth="1.2" strokeLinecap="round" />
    </svg>
  );
}
