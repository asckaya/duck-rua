import { useEffect, useRef, useState } from 'react';
import type { ReactNode, RefObject } from 'react';
import type { Observation } from './api';
import { useT } from './i18n';
import { Split } from './Split';
import { Num, cn } from './ui';
import { useCamera, type Camera } from './useCamera';
import { useWebrtc, type WebrtcStatus } from './useWebrtc';
import { CameraOff, ChevronRight } from 'lucide-react';
import { SignalBackdrop } from './icons';

type Size = { w: number; h: number };

type Props = {
  openSettings: () => void;
  /** The daemon says there is no simulator attached; do not show a second eye at all. */
  simEnabled: boolean;
  observation: Observation | null;
  stateText: string | null;
  headShare: number;
  onHeadShare: (share: number) => void;
  /** True while the seam should sit where the two pictures' shapes put it. */
  fit: boolean;
  onManualShare: () => void;
  onExpand: (src: string, alt: string) => void;
};

function Pane({
  title,
  camera,
  empty,
  onExpand,
  onSize,
  className,
}: {
  title: string;
  camera: Camera;
  empty: ReactNode;
  onExpand: (src: string, alt: string) => void;
  onSize?: (size: Size) => void;
  className?: string;
}) {
  const t = useT();
  const [size, setSize] = useState<Size | null>(null);
  const src = camera.stream ?? camera.url;

  return (
    <div className={cn('relative min-w-0 overflow-hidden', className)}>
      {src ? (
        <button
          type="button"
          className="group absolute inset-0 z-10 cursor-zoom-in"
          aria-label={t('放大{title}画面', 'Enlarge the {title} view', { title })}
          onClick={() => onExpand(src, t('{title}画面', '{title} view', { title }))}
        >
          <img
            src={src}
            alt={t('{title}画面', '{title} view', { title })}
            className="h-full w-full object-contain"
            onError={camera.stream ? camera.dropStream : undefined}
            onLoad={(event) => {
              const next = {
                w: event.currentTarget.naturalWidth,
                h: event.currentTarget.naturalHeight,
              };
              setSize(next);
              onSize?.(next);
            }}
          />
          <span className="absolute inset-0 bg-transparent transition-colors duration-150 group-hover:bg-ink/[0.04]" />
        </button>
      ) : (
        <div className="camera-placeholder absolute inset-0 flex flex-col items-center justify-center px-3 text-center">
          {empty}
        </div>
      )}

      <span
        className={cn(
          'pointer-events-none absolute left-2 top-2 z-20 rounded-[3px] px-1.5 py-[1px]',
          'bg-black/40 font-mono text-[11px] text-white backdrop-blur-sm',
          !src && 'hidden',
        )}
      >
        {title}
        {size ? ` ${size.w}×${size.h}` : ''}
      </span>
    </div>
  );
}

function WebrtcPane({
  title,
  videoRef,
  rotation,
  size,
  status,
  note,
}: {
  title: string;
  videoRef: RefObject<HTMLVideoElement | null>;
  rotation: number;
  size: Size | null;
  status: WebrtcStatus;
  note: string | null;
}) {
  const t = useT();
  const turn = rotation === 90 ? 'turn90' : rotation === 180 ? 'turn180' : rotation === 270 ? 'turn270' : '';

  return (
    <div className="relative min-w-0 overflow-hidden">
      <div className="webrtc-stage absolute inset-0">
        <video ref={videoRef} className={cn('webrtc-video', turn)} autoPlay muted playsInline />
      </div>
      {status !== 'live' && (
        <div className="absolute inset-0 z-10 flex flex-col items-center justify-center gap-2 bg-void/60 px-3 text-center">
          <span className="font-mono text-[11px] text-ink-3">
            {t('连接实时画面…', 'Connecting live view…')}
          </span>
          {note ? <span className="max-w-full text-[11px] text-ink-3">{note}</span> : null}
        </div>
      )}
      <span
        className={cn(
          'pointer-events-none absolute left-2 top-2 z-20 rounded-[3px] px-1.5 py-[1px]',
          'bg-black/40 font-mono text-[11px] text-white backdrop-blur-sm',
          status !== 'live' && 'hidden',
        )}
      >
        {title}
        {size ? ` ${size.w}×${size.h}` : ''}
      </span>
    </div>
  );
}

function Strip({ observation, stateText }: { observation: Observation | null; stateText: string | null }) {
  const t = useT();
  if (!observation) {
    return (
      <div className="flex items-center justify-center gap-2 px-3 py-3 text-xs">
        <span className="size-1.5 rounded-full bg-ink-3" />
        <span className="shrink-0 text-ink-2">{t('暂无观测', 'No data')}</span>
        <span className="truncate text-ink-3" title={stateText ?? undefined}>
          {stateText ?? t('等待机器人连接', 'Waiting for the robot')}
        </span>
      </div>
    );
  }

  const blocked = !observation.gate.ok;
  const pairs: Array<[string, string]> = [
    ['x', observation.pose.x.toFixed(3)],
    ['y', observation.pose.y.toFixed(3)],
    ['ψ', observation.pose.yaw.toFixed(2)],
    ['z', observation.trunk_height_m.toFixed(3)],
  ];

  return (
    <div className="flex flex-wrap justify-evenly items-center gap-x-2 gap-y-1 px-3 py-2 font-mono text-xs">
      {pairs.map(([key, value]) => (
        <span key={key} className="inline-flex items-baseline gap-1">
          <span className="text-xs text-ink-3">{key}</span>
          <Num className="text-ink">{value}</Num>
        </span>
      ))}
      {blocked ? (
        <span className="ml-auto inline-flex items-baseline gap-2 rounded-[4px] bg-rust/12 px-1.5 py-0.5">
          <span className="text-rust">
            {t('拦住 · {why}', 'blocked · {why}', {
              why: observation.gate.why ?? t('未知原因', 'unknown reason'),
            })}
          </span>
          <span className="hidden text-[10px] text-ink-3 sm:inline">{observation.gate.hint ?? ''}</span>
        </span>
      ) : null}
    </div>
  );
}

export function Eyes({
  openSettings,
  simEnabled,
  observation,
  stateText,
  headShare,
  onHeadShare,
  fit,
  onManualShare,
  onExpand,
}: Props) {
  const t = useT();
  const plate = useRef<HTMLDivElement>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const [fallback, setFallback] = useState(false);
  const head = useCamera('/api/frame', 320, fallback);
  const webrtc = useWebrtc(videoRef, !fallback, () => setFallback(true));
  const sim = useCamera('/api/view', 420, simEnabled);
  const both = simEnabled && !!(sim.url || sim.stream);

  const [headSize, setHeadSize] = useState<Size | null>(null);
  const [simSize, setSimSize] = useState<Size | null>(null);
  const headW = webrtc.size?.w;
  const headH = webrtc.size?.h;

  useEffect(() => {
    if (headW && headH) setHeadSize({ w: headW, h: headH });
  }, [headW, headH]);

  const aspect = (size: Size | null) => (size && size.w > 0 && size.h > 0 ? size.w / size.h : null);
  const headAspect = aspect(headSize);
  const simAspect = aspect(simSize);

  // Where the seam has to be for neither picture to be letterboxed: the two widths that make
  // both panes the same height. Portrait beside 16:9 is 0.56 : 1.78, so the seam lands near a
  // quarter rather than the middle — which reads as "the alignment is wrong".
  const fitted = both && headAspect && simAspect ? headAspect / (headAspect + simAspect) : null;

  useEffect(() => {
    if (!fit || fitted === null) return;
    if (Math.abs(fitted - headShare) < 0.005) return;
    onHeadShare(fitted);
  }, [fit, fitted, headShare, onHeadShare]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div
        ref={plate}
        className="viewfinder relative mx-3 min-h-0 flex-1 overflow-hidden rounded-[10px] text-white"
      >
        <div
          className="grid h-full"
          style={{ gridTemplateColumns: both ? `${headShare}fr ${1 - headShare}fr` : '1fr' }}
        >
          {fallback ? (
            <Pane
              title={t('头相机', 'Head camera')}
              camera={head}
              onExpand={onExpand}
              onSize={setHeadSize}
              empty={
                <>
                  <SignalBackdrop />
                  <div className="camera-message flex flex-col items-center">
                    <CameraOff size={30} strokeWidth={1.3} className="mb-4 text-ink-3" />
                    <b className="text-[16px] font-medium tracking-tight">
                      {t('等待相机信号', 'Waiting for camera')}
                    </b>
                    <button
                      type="button"
                      title={head.note ?? undefined}
                      className="mt-2 inline-flex items-center gap-1 text-[13px] text-pond hover:underline"
                      onClick={openSettings}
                    >
                      {t('检查画面来源', 'Check camera settings')} <ChevronRight size={14} />
                    </button>
                  </div>
                </>
              }
            />
          ) : (
            <WebrtcPane
              title={t('头相机', 'Head camera')}
              videoRef={videoRef}
              rotation={webrtc.rotation}
              size={webrtc.size}
              status={webrtc.status}
              note={webrtc.note}
            />
          )}
          {both && (
            <Pane
              title={t('仿真视', 'Sim view')}
              camera={sim}
              onExpand={onExpand}
              onSize={setSimSize}
              className="border-l border-line"
              empty={<span className="font-mono text-[10.5px] text-ink-3">{t('连线中…', 'connecting…')}</span>}
            />
          )}
        </div>

        {both && (
          <Split
            axis="x"
            unit="ratio"
            className="absolute inset-y-0 z-30 -translate-x-1/2"
            value={headShare}
            min={0.18}
            max={0.82}
            initial={fitted ?? 0.5}
            extentRef={plate}
            label={t('头相机与仿真画面的分隔', 'Divider between the head camera and the sim view')}
            onChange={(share) => {
              onManualShare();
              onHeadShare(share);
            }}
          />
        )}
      </div>

      <Strip observation={observation} stateText={stateText} />
    </div>
  );
}
