import { useCallback, useEffect, useRef, useState } from 'react';
import { getSkills, getSounds, getState, getStatus } from './api';
import { Dashboard } from './Dashboard';
import { StatusBar } from './StatusBar';
import { useConversation } from './useConversation';
import { Settings } from './Settings';
import { Split } from './Split';
import { Talk } from './Talk';
import { useLocale, useT } from './i18n';
import { DEFAULT_PREFS, usePrefs } from './store';
import { usePoll } from './usePoll';
import { useTeleop } from './useTeleop';
import { Button, cn, useMedia } from './ui';
import { Gamepad2, MessageSquare, Scan, X } from 'lucide-react';

export function App() {
  const t = useT();
  const active = useLocale();
  const layout = usePrefs();
  const { prefs, update } = layout;
  const [sensors, setSensors] = useState(false);
  const compact = useMedia('(max-width: 799px), (max-height: 599px)');
  const wide = useMedia('(min-width: 1080px)') && !compact;
  const [drawer, setDrawer] = useState<'camera' | 'model' | null>(null);
  const [sources, setSources] = useState(0);
  const [sheet, setSheet] = useState(false);
  const [viewer, setViewer] = useState<{ src: string; alt: string } | null>(null);
  const [toast, setToast] = useState<{ text: string; bad: boolean } | null>(null);
  // The drawer starts below the rail, so STOP stays reachable while settings are open.
  const rail = useRef<HTMLElement>(null);
  const [railH, setRailH] = useState(60);

  useEffect(() => {
    document.documentElement.lang = active === 'en' ? 'en' : 'zh-CN';
  }, [active]);

  useEffect(() => {
    if (wide) setSheet(false);
  }, [wide]);

  const status = usePoll(getStatus, 8000);
  const state = usePoll(getState, 1000);
  const skillsPoll = usePoll(getSkills, 5000);
  const soundsPoll = usePoll(getSounds, 15000);

  const observation = state.error ? null : (state.value?.observation ?? null);
  const info = status.value;
  const teleop = useTeleop(!drawer && !viewer && !sheet && !(compact && sensors), !compact);
  const conversation = useConversation(info, prefs.tts, state.refresh, status.refresh);
  const halt = () => {
    teleop.releaseAll();
    void conversation.halt();
  };
  const haltRef = useRef(halt);
  haltRef.current = halt;
  const expand = (src: string, alt: string) => setViewer({ src, alt });
  const notify = useCallback((text: string, bad = false) => setToast({ text, bad }), []);

  useEffect(() => {
    const element = rail.current;
    if (!element) return;
    const measure = () => setRailH(Math.round(element.getBoundingClientRect().height));
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    measure();
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape') return;
      if (viewer) {
        setViewer(null);
        return;
      }
      if (drawer) {
        setDrawer(null);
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
      entries={conversation.entries}
      busy={conversation.busy}
      status={info}
      asr={info?.asr === true}
      recorder={conversation.recorder}
      ears={conversation.ears}
      onVoice={conversation.send}
      ttsSupported={conversation.ttsSupported}
      ttsOn={prefs.tts}
      onTts={() => update({ tts: !prefs.tts })}
      onSend={conversation.send}
      onStop={halt}
      onClear={conversation.clear}
      onExpand={expand}
    />
  );

  return (
    <div
      className="flex h-dvh flex-col overflow-hidden bg-void"
      style={{ '--rail-h': `${railH}px` } as React.CSSProperties}
    >
      <StatusBar
        rail={rail}
        info={info}
        observation={observation}
        offline={!!state.error}
        arm={teleop.held.length > 0}
        halt={halt}
        openSettings={() => {
          setSheet(false);
          setDrawer('model');
        }}
      />

      <main className="deck flex min-h-0 w-full">
        <Dashboard
          sources={sources}
          layout={layout}
          sensors={sensors}
          observation={observation}
          stateText={state.error ? null : (state.value?.text ?? null)}
          simEnabled={info?.view !== false}
          skills={skillsPoll.value ?? observation?.skills ?? []}
          sounds={soundsPoll.value ?? []}
          teleop={teleop}
          runTool={conversation.runTool}
          onExpand={expand}
          openSettings={() => {
            setSheet(false);
            setDrawer('camera');
          }}
        />
        {wide && (
          <>
            <Split
              axis="x"
              unit="px"
              value={prefs.rail}
              min={300}
              max={Math.min(520, window.innerWidth - 720)}
              initial={DEFAULT_PREFS.rail}
              invert
              label={t('所见与说话栏的分隔', 'Divider between the eyes and the talk column')}
              onChange={(value) => update({ rail: value })}
            />
            <aside
              className="panel m-4 ml-2 flex min-h-0 shrink-0 flex-col rounded-panel"
              style={{ width: `min(${prefs.rail}px, 100vw - 720px)` }}
              aria-label={t('对话', 'Chat')}
            >
              {talk}
            </aside>
          </>
        )}
      </main>

      {!wide && (
        <>
          <nav className="flex shrink-0 justify-evenly border-t border-line bg-panel pb-[env(safe-area-inset-bottom)]">
            {compact && (
              <>
                <button type="button" aria-pressed={!sensors} onClick={() => setSensors(false)}>
                  <Gamepad2 size={19} />
                  {t('控制', 'Control')}
                </button>
                <button
                  type="button"
                  aria-pressed={sensors}
                  onClick={() => {
                    teleop.releaseAll();
                    setSensors(true);
                  }}
                >
                  <Scan size={18} />
                  {t('传感器', 'Sensors')}
                </button>
              </>
            )}
            <button type="button" onClick={() => setSheet(true)}>
              <MessageSquare size={18} />
              {t('对话', 'Chat')}
              {conversation.entries.length > 0 && <span>{conversation.entries.length}</span>}
            </button>
          </nav>
          <div
            className={cn(
              'fixed inset-0 z-40 bg-black/30 backdrop-blur-[2px] transition-opacity duration-200',
              sheet ? 'opacity-100' : 'pointer-events-none opacity-0',
            )}
            onClick={() => setSheet(false)}
            aria-hidden="true"
          />
          <div
            className={cn(
              'fixed inset-x-0 bottom-0 z-50 flex h-[min(88dvh,calc(100dvh-var(--rail-h)))] flex-col rounded-t-2xl border-t border-line bg-panel',
              'transition-transform duration-250 ease-out',
              sheet ? 'translate-y-0' : 'pointer-events-none translate-y-full',
            )}
            role="dialog"
            aria-modal="true"
            aria-label={t('对话', 'Chat')}
            inert={!sheet}
          >
            <div className="flex justify-center py-1.5">
              <span aria-hidden="true" className="h-1 w-10 rounded-full bg-line" />
            </div>
            <Button
              size="icon"
              variant="quiet"
              className="absolute right-2 top-6"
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
        open={!!drawer}
        initialSection={drawer ?? 'model'}
        onClose={() => setDrawer(null)}
        notify={notify}
        onSaved={() => {
          setSources((n) => n + 1);
          status.refresh();
          skillsPoll.refresh();
          soundsPoll.refresh();
        }}
      />

      {viewer && (
        <div
          className="fixed inset-x-0 bottom-0 top-[var(--rail-h)] z-[55] grid place-items-center bg-black/90 text-white p-4 backdrop-blur"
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
