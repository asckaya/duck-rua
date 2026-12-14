import type { Ref } from 'react';
import { BatteryMedium, Cpu, Activity, ShieldCheck, Settings2, Square } from 'lucide-react';
import type { Status, Observation } from './api';
import { useT } from './i18n';
import { Mark } from './icons';
import { Button, Kbd, Num, cn } from './ui';

function Readout({
  label,
  value,
  aside,
  tone = 'plain',
  icon: Icon,
  className,
}: {
  label: string;
  value: string;
  aside?: React.ReactNode;
  tone?: 'plain' | 'ok' | 'bad' | 'mute';
  icon: typeof Cpu;
  className?: string;
}) {
  return (
    <div className={cn('flex min-w-0 items-center gap-2 px-3 lg:px-5', className)}>
      <Icon size={17} className="shrink-0 text-ink-3" />
      <span className="text-xs text-ink-3 whitespace-nowrap">{label}</span>
      <span className="flex min-w-0 items-baseline gap-1.5">
        <Num
          className={cn(
            'truncate text-[13px] font-medium',
            tone === 'plain' && 'text-ink',
            tone === 'ok' && 'text-reed',
            tone === 'bad' && 'text-rust',
            tone === 'mute' && 'text-ink-3',
          )}
        >
          {value}
        </Num>
        {aside ? <span className="truncate font-mono text-[11px] text-ink-3">{aside}</span> : null}
      </span>
    </div>
  );
}

export function StatusBar({
  rail,
  info,
  observation,
  offline,
  arm,
  halt,
  openSettings,
}: {
  rail: Ref<HTMLElement>;
  info: Status | null;
  observation: Observation | null;
  offline: boolean;
  arm: boolean;
  halt: () => void;
  openSettings: () => void;
}) {
  const t = useT();
  const gate = observation?.gate;
  const percent = observation?.percent ?? null;
  return (
    <header
      ref={rail}
      className={cn(
        'relative z-[60] grid shrink-0 items-center border-b border-line bg-panel backdrop-blur',
        'grid-cols-[minmax(0,1fr)_auto] sm:grid-cols-[auto_minmax(0,1fr)_auto] sm:items-stretch',
      )}
    >
      <div className="flex min-w-0 items-center gap-2.5 py-3 pl-4 pr-3 sm:pl-6 sm:pr-6">
        <Mark size={34} className="text-pond" />
        <div className="leading-tight">
          <h1 className="text-[19px] font-semibold tracking-tight">MicroDuck</h1>
          <span className="font-mono text-[10px] tracking-[0.12em] text-ink-3">
            AGENTD{info ? ` v${info.version}` : ''}
          </span>
        </div>
      </div>
      <div className="col-span-2 row-start-2 flex min-w-0 items-center border-t border-line-soft py-2 sm:col-span-1 sm:col-start-2 sm:row-start-1 sm:border-t-0 sm:justify-center">
        <Readout
          icon={Cpu}
          label={t('模型', 'Model')}
          value={
            info
              ? info.llm
                ? (info.model.split(' via ')[0].split('/').pop() ?? info.model)
                : t('未配置', 'Not set')
              : '—'
          }
          tone={info?.llm ? 'plain' : 'mute'}
          className="hidden lg:flex max-w-56"
        />
        <Readout
          icon={BatteryMedium}
          label={t('电量', 'Power')}
          value={observation ? `${observation.volts.toFixed(2)} V` : '—'}
          aside={percent === null ? undefined : `${Math.round(percent)}%`}
          tone={percent !== null && percent < 20 ? 'bad' : 'plain'}
        />
        <Readout
          icon={Activity}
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
          icon={ShieldCheck}
          label={t('运动保护', 'Guard')}
          value={
            gate
              ? gate.ok
                ? t('正常', 'Clear')
                : t('拦住 {why}', 'blocked {why}', { why: gate.why ?? '' })
              : offline
                ? t('离线', 'Offline')
                : '—'
          }
          aside={gate?.ok ? undefined : <span className="hidden sm:inline">{gate?.hint}</span>}
          tone={gate ? (gate.ok ? 'ok' : 'bad') : offline ? 'bad' : 'mute'}
          className="max-w-[13rem]"
        />
      </div>

      <div className="col-start-2 row-start-1 flex items-center gap-1.5 py-2 pl-1 pr-2 sm:col-start-3 sm:pr-6">
        <Button
          size="icon"
          variant="ghost"
          className="size-9 mr-1"
          onClick={openSettings}
          aria-label={t('设置', 'Settings')}
          title={t('设置', 'Settings')}
        >
          <Settings2 size={18} />
        </Button>
        <button
          type="button"
          onClick={halt}
          title={t('立刻停车（Esc）', 'Stop now (Esc)')}
          className={cn(
            'inline-flex h-9 select-none items-center gap-1.5 rounded-lg border border-transparent px-3.5',
            'bg-[#c93842] text-[12px] font-semibold tracking-[0.1em] text-white',
            'transition-[filter,box-shadow] duration-150 hover:brightness-110 active:translate-y-px',
            arm && 'shadow-[0_0_0_2px] shadow-bill/60',
          )}
        >
          <Square size={12} fill="currentColor" /> STOP
          <Kbd className="hidden sm:inline-flex">Esc</Kbd>
        </button>
      </div>
    </header>
  );
}
