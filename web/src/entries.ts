import type { Shot } from './api';

export type Entry =
  | { id: number; at: string; kind: 'you'; text: string }
  /** What the daemon's ears heard, when the sentence was spoken instead of typed. */
  | { id: number; at: string; kind: 'heard'; text: string; language?: string }
  | { id: number; at: string; kind: 'duck'; text: string }
  | { id: number; at: string; kind: 'call'; name: string; args: unknown }
  | {
      id: number;
      at: string;
      kind: 'result';
      name: string;
      text: string;
      failed: boolean;
      shots: Shot[];
      /** Pictures the daemon reported but did not attach (its result events carry a count). */
      more: number;
    }
  | { id: number; at: string; kind: 'note'; text: string };

export const stamp = () => new Date().toLocaleTimeString('zh-CN', { hour12: false });

export const shotUrl = (shot: Shot) => `data:${shot.mime};base64,${shot.data_base64}`;
