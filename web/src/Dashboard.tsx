import { useState } from 'react';
import { Activity, Video, Move, Map, Scan, type LucideIcon } from 'lucide-react';
import { getTof, type Observation, type Sound } from './api';
import { BodyFacts } from './BodyFacts';
import { Eyes } from './Eyes';
import { Hands } from './Hands';
import { MapView } from './MapView';
import { TofView } from './TofView';
import { useT } from './i18n';
import { usePoll } from './usePoll';
import type { useTeleop } from './useTeleop';
import type { usePrefs } from './store';
import { cn } from './ui';

type Props = {
  layout: ReturnType<typeof usePrefs>;
  observation: Observation | null;
  stateText: string | null;
  simEnabled: boolean;
  skills: string[];
  sounds: Sound[];
  teleop: ReturnType<typeof useTeleop>;
  runTool: (name: string, args: unknown) => Promise<void>;
  onExpand: (src: string, alt: string) => void;
  openSettings: () => void;
  sensors: boolean;
  sources: number;
};

function Panel({
  icon: Icon,
  title,
  detail,
  children,
  className,
}: {
  icon: LucideIcon;
  title: string;
  detail?: React.ReactNode;
  children: React.ReactNode;
  className?: string;
}) {
  return (
    <section className={cn('panel flex min-h-0 min-w-0 flex-col overflow-hidden rounded-panel', className)}>
      <header className="flex shrink-0 items-center gap-2 px-4 h-[54px]">
        <Icon size={18} strokeWidth={1.65} />
        <h2 className="text-[14px] font-medium">{title}</h2>
        <div className="ml-auto text-xs text-ink-3">{detail}</div>
      </header>
      {children}
    </section>
  );
}

function Sensors({ observation }: Pick<Props, 'observation'>) {
  const t = useT();
  const [tab, setTab] = useState<'depth' | 'body' | null>(null);
  const depth = usePoll(getTof, 200, tab !== 'body');
  const body = tab ? tab === 'body' : !!observation && !depth.value?.cells?.length;
  return (
    <Panel
      icon={body ? Activity : Scan}
      title={t('传感器', 'Sensors')}
      detail={
        <div className="inline-flex rounded-lg bg-well p-0.5">
          {[false, true].map((isBody) => (
            <button
              key={String(isBody)}
              type="button"
              aria-pressed={body === isBody}
              onClick={() => setTab(isBody ? 'body' : 'depth')}
              className="rounded-md px-2.5 py-1 aria-pressed:bg-raise aria-pressed:text-ink aria-pressed:shadow-sm"
            >
              {isBody ? t('机身', 'Body') : t('深度', 'Depth')}
            </button>
          ))}
        </div>
      }
    >
      <div className="flex min-h-0 flex-1 flex-col overflow-y-auto">
        {body ? <BodyFacts obs={observation} /> : <TofView tof={depth.error ? null : depth.value} />}
      </div>
    </Panel>
  );
}

export function Dashboard({
  layout,
  observation,
  stateText,
  simEnabled,
  skills,
  sounds,
  teleop,
  runTool,
  onExpand,
  openSettings,
  sensors,
  sources,
}: Props) {
  const t = useT();
  const { prefs, update } = layout;
  return (
    <div className="workspace">
      <div className={cn('instruments', sensors && 'compact-hidden')}>
        <Panel icon={Video} title={t('实时画面', 'Camera')} detail={observation?.frame}>
          <Eyes
            key={sources}
            simEnabled={simEnabled}
            observation={observation}
            stateText={stateText}
            headShare={prefs.head}
            fit={prefs.headFit}
            onHeadShare={(head) => update({ head })}
            onManualShare={() => update({ headFit: false })}
            onExpand={onExpand}
            openSettings={openSettings}
          />
        </Panel>
        <Panel
          icon={Move}
          title={t('运动控制', 'Motion control')}
          detail={t('按住移动 · 松开即停', 'Hold to move · release to stop')}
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
      <div className={cn('instruments', !sensors && 'compact-hidden')}>
        <Sensors observation={observation} />
        <Panel icon={Map} title={t('里程计', 'Odometry')} detail={t('1 m / 格', '1 m per square')}>
          <div className="min-h-0 flex-1">
            <MapView observation={observation} />
          </div>
        </Panel>
      </div>
    </div>
  );
}
