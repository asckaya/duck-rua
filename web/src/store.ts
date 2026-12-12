import { useCallback, useEffect, useState } from 'react';

/** Everything the owner can adjust, kept in one object so a reload looks like the last visit. */
export type Prefs = {
  /** transcript column width, px */
  rail: number;
  /** odometry pane height, px */
  mapH: number;
  /** head camera's share of the two-eyed plate, 0..1 */
  head: number;
  /**
   * Whether that share should keep following the two pictures' own shapes.
   *
   * A portrait head camera and a 16:9 view of the duck cannot both fill a seam that sits at
   * the midpoint: one of them gets a letterbox and the plate looks broken. While this is true
   * the seam goes where the aspect ratios put it, which is the only split with no bars at all.
   * Dragging the seam turns it off, because a person who moves a divider means it.
   */
  headFit: boolean;
  closed: { eyes: boolean; tof: boolean; map: boolean; hands: boolean };
  tts: boolean;
};

export const DEFAULT_PREFS: Prefs = {
  rail: 360,
  mapH: 124,
  head: 0.5,
  headFit: true,
  closed: { eyes: false, tof: false, map: false, hands: false },
  tts: false,
};

const KEY = 'microduck.panel.v1';

const between = (n: unknown, lo: number, hi: number, fallback: number) =>
  typeof n === 'number' && Number.isFinite(n) ? Math.min(hi, Math.max(lo, n)) : fallback;

function load(): Prefs {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? '{}') as Partial<Prefs>;
    return {
      rail: between(raw.rail, 280, 640, DEFAULT_PREFS.rail),
      mapH: between(raw.mapH, 96, 480, DEFAULT_PREFS.mapH),
      head: between(raw.head, 0.22, 0.78, DEFAULT_PREFS.head),
      headFit: typeof raw.headFit === 'boolean' ? raw.headFit : DEFAULT_PREFS.headFit,
      closed: { ...DEFAULT_PREFS.closed, ...(raw.closed ?? {}) },
      tts: typeof raw.tts === 'boolean' ? raw.tts : DEFAULT_PREFS.tts,
    };
  } catch {
    return DEFAULT_PREFS;
  }
}

export function usePrefs() {
  const [prefs, setPrefs] = useState<Prefs>(load);

  useEffect(() => {
    try {
      localStorage.setItem(KEY, JSON.stringify(prefs));
    } catch {
      // Private browsing: the panel still works, it just forgets the layout.
    }
  }, [prefs]);

  const update = useCallback((patch: Partial<Prefs>) => {
    setPrefs((current) => ({ ...current, ...patch }));
  }, []);

  const toggleSection = useCallback((section: keyof Prefs['closed']) => {
    setPrefs((current) => ({
      ...current,
      closed: { ...current.closed, [section]: !current.closed[section] },
    }));
  }, []);

  return { prefs, update, toggleSection };
}
