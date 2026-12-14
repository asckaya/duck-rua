/** The whole client of agentd's panel API. One file, so the contract is readable in one sitting. */
import { t as tx } from './i18n';

export type Gate = { ok: boolean; why: string | null; hint: string | null };

export type Driving = { source: string | null; pad: boolean; limited_by: string[] };

export type Voice = { asr: boolean; tts: boolean; asr_backend: string; tts_backend: string };

export type Attitude = { pitch_deg: number; roll_deg: number; yaw_rate: number };
export type LoopHealth = {
  target_hz: number;
  achieved_hz: number | null;
  missed: number;
  last_tick_age_ms: number | null;
};
export type ImuHealth = { ready: boolean; stale_blocks: number };
export type Motors = { max_c: number; hottest: string };
export type Hearing = { petting: boolean; noises: number; voices: number };
export type Life = { boots: number; falls: number; distance_m: number; powered_s: number };

/**
 * The occupancy grid `mapd` last answered. Row-major from the lowest y, one character per cell:
 * `?` unknown, `.` free, `#` occupied.
 */
export type MapGrid = {
  res_m: number;
  origin: [number, number];
  width: number;
  height: number;
  cells: string;
  /** Where the duck was in the map when this grid was drawn — the map-to-odom transform. */
  pose?: { x: number; y: number; yaw: number };
};

export type Observation = {
  t: number;
  frame: string;
  pose: { x: number; y: number; yaw: number };
  trunk_height_m: number;
  volts: number;
  percent: number;
  fallen: boolean;
  limp: boolean;
  picked_up: boolean;
  policy: string;
  mode: string;
  enabled: boolean;
  homed: boolean;
  sitting: boolean;
  driving: Driving;
  skills: string[];
  voice: Voice;
  gate: Gate;
  /** Nearest thing in front, metres, from the head's depth sensor. null is "not measured". */
  front_m: number | null;
  attitude: Attitude | null;
  imu: ImuHealth | null;
  loop_health: LoopHealth;
  motors: Motors | null;
  head: number[];
  head_joints: string[];
  hearing: Hearing | null;
  /** Joints whose impact guard tripped, as `name(flag)`. */
  impacts: string[];
  life: Life | null;
  /** What the handheld pad's buttons run. null when this daemon publishes no bindings. */
  pad: Pad | null;
  /** The map `mapd` is building, when there is one. */
  map_grid?: MapGrid;
};

/**
 * One pad button. An empty `skill` means somebody switched the button off on purpose — a
 * different fact from a button that runs a skill this duck does not have, which carries `error`.
 */
export type PadButton = {
  button: string;
  skill: string;
  overridden: boolean;
  error: string | null;
};

export type Pad = { buttons: PadButton[] };

/**
 * The head's depth sensor. One cell is one zone, and the three shapes are the sensor's own three
 * answers — a range, nothing in range, a measurement that failed — rather than one number with a
 * magic value for "no reading".
 */
export type TofCell = { m: number } | { none: true } | { failed: number };

export type Tof = {
  connected: boolean;
  sensor: string | null;
  unavailable: string | null;
  hz: number;
  socket: string;
  rows: number;
  cols: number;
  seq: number | null;
  at_us: number | null;
  valid: number | null;
  nearest: { row: number; col: number; m: number } | null;
  cells: TofCell[];
};

export type Status = {
  version: string;
  llm: boolean;
  model: string;
  camera: boolean;
  view: boolean;
  tools: string[];
  config_path: string;
  /** Server-side ears and mouth. Absent on a daemon built before /api/voice existed. */
  asr?: boolean;
  tts?: boolean;
  asr_model?: string;
  tts_model?: string;
  tts_voice?: string;
  /** How many processes are reading `/api/mic` — the `listen` face, in practice. */
  ears?: number;
};

export type StateBody = { observation?: Observation; text?: string; failed?: boolean };

export type Sound = { name: string; args: unknown; label: string };

export type Shot = { mime: string; data_base64: string };

/**
 * One tool call's answer. `shots` are the pictures that came attached; `more` counts the ones the
 * daemon only reported, which is how its result events carry them (a number, not the bytes).
 */
export type ToolOutput = { text: string; failed: boolean; shots: Shot[]; more: number };

export type SpeechConfig = {
  base: string;
  model: string;
  key_set: boolean;
};

export type AsrConfig = SpeechConfig & { language: string };

export type TtsConfig = SpeechConfig & { voice: string; format: string };

export type Config = {
  llm: { base: string; model: string; key_set: boolean; reasoning: string };
  camera: { url: string; width: number };
  view: { host: string };
  asr: AsrConfig;
  tts: TtsConfig;
};

export type ConfigPatch = {
  llm?: { base: string; model: string; key: string | null; reasoning: string };
  camera?: { url: string; width: number };
  view?: { host: string };
  asr?: { base: string; model: string; key: string | null; language: string };
  tts?: { base: string; model: string; key: string | null; voice: string; format: string };
};

/** What POST /api/speak sends back: a mouth that can be tried without saying anything. */
export type Spoken = { ok: boolean; audio?: { mime: string; b64: string }; error?: string };

export type TestResult = { ok: boolean; detail: string };

export type ChatEvent =
  | { kind: 'heard'; text: string; language?: string }
  | { kind: 'tool'; name: string; args: unknown }
  | { kind: 'result'; name: string; text: string; failed: boolean; images: Shot[] | number }
  | { kind: 'reply'; text: string }
  | { kind: 'audio'; mime: string; b64: string; bytes?: number }
  | { kind: 'speak'; text: string }
  | { kind: 'spoke'; bytes: number; ms: number }
  | { kind: 'notice'; text: string }
  | { kind: 'failure'; text: string }
  | { kind: 'done' };

/** One frame of `GET /api/play`: a slice of the duck's mouth, `s16le`, still being made. */
export type PlayEvent = { kind: 'audio'; rate: number; channels: number; pcm: string };

/**
 * One frame of `GET /api/heard`, the ear session the daemon runs against the microphone this page
 * uploads. It is a live log, not a turn: a word can be recognised twice before the sentence is
 * transcribed, and `say` is what the duck is about to utter while `reply` is the sentence behind
 * it.
 */
export type HeardEvent =
  | { kind: 'word'; word: string }
  | { kind: 'segment'; ms: number }
  | { kind: 'heard'; text: string }
  | { kind: 'say'; text: string }
  | { kind: 'reply'; text: string }
  | { kind: 'spoke'; bytes: number; ms: number }
  | { kind: 'failure'; text: string }
  | { kind: 'closed'; why: string };

export type Twist = { vx: number; vy: number; vyaw: number };

async function read(response: Response): Promise<string> {
  const text = await response.text();
  if (!response.ok) throw new Error(text.trim() || `${response.status} ${response.statusText}`);
  return text;
}

export async function getJson<T>(url: string, signal?: AbortSignal): Promise<T> {
  const response = await fetch(url, { signal, headers: { accept: 'application/json' } });
  return JSON.parse(await read(response)) as T;
}

export async function postJson<T>(url: string, body: unknown, signal?: AbortSignal): Promise<T> {
  const response = await fetch(url, {
    method: 'POST',
    signal,
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body ?? {}),
  });
  return JSON.parse(await read(response)) as T;
}

export const getStatus = () => getJson<Status>('/api/status');
export const getState = () => getJson<StateBody>('/api/state');

export async function getTof(signal?: AbortSignal): Promise<Tof> {
  return getJson<Tof>('/api/tof', signal);
}

export async function getSkills(): Promise<string[]> {
  const body = await getJson<{ skills?: string[] }>('/api/skills');
  return body.skills ?? [];
}

export async function getSounds(): Promise<Sound[]> {
  const body = await getJson<{ sounds?: Sound[] }>('/api/sounds');
  return (body.sounds ?? []).filter((sound) => sound?.name && sound?.args !== undefined);
}

/**
 * The shape this was written against nests the three groups under `config` and reports only a
 * count of images; the contract flattens them. Reading both means the panel still fills in
 * against a daemon that has not been rebuilt yet, instead of showing an empty drawer.
 */
type RawConfig = Partial<Config> & { config?: Partial<Config>; path?: string };

export async function getConfig(): Promise<{ config: Config; path: string }> {
  const raw = await getJson<RawConfig>('/api/config');
  const flat = (raw.config ?? raw) as Partial<Config>;
  return {
    config: {
      llm: { base: '', model: '', key_set: false, reasoning: '', ...flat.llm },
      camera: { url: '', width: 512, ...flat.camera },
      view: { host: '', ...flat.view },
      asr: { base: '', model: '', key_set: false, language: 'zh', ...flat.asr },
      tts: { base: '', model: '', key_set: false, voice: '', format: 'wav', ...flat.tts },
    },
    path: raw.path ?? '',
  };
}

export async function saveConfig(patch: ConfigPatch): Promise<{ ok: boolean; status?: Status }> {
  const body = await postJson<{ ok?: boolean; status?: Status; config?: unknown }>(
    '/api/config',
    patch,
  );
  return { ok: body.ok ?? true, status: body.status };
}

export async function testModel(probe: { base: string; model: string; key: string }) {
  const body = await postJson<{ ok: boolean; detail?: string; text?: string; error?: string }>(
    '/api/test',
    probe,
  );
  return { ok: body.ok, detail: body.detail ?? body.text ?? body.error ?? '' };
}

export async function callTool(name: string, args: unknown): Promise<ToolOutput> {
  const body = await postJson<{ text?: string; failed?: boolean; images?: unknown }>('/api/tool', {
    name,
    args: args ?? {},
  });
  const shots = Array.isArray(body.images) ? (body.images as Shot[]) : [];
  const reported = typeof body.images === 'number' ? body.images : shots.length;
  return {
    text: body.text ?? '',
    failed: body.failed === true,
    shots,
    more: Math.max(0, reported - shots.length),
  };
}

export const teleop = (twist: Twist) => postJson<{ ok: boolean }>('/api/teleop', twist);

/**
 * Read one server-sent-event body and hand every frame to `onEvent` as it lands.
 *
 * `/api/chat`, `/api/voice`, `/api/play` and `/api/heard` all speak the same dialect, so the
 * parsing lives here once. A frame that is not JSON is skipped: one unreadable event is not a
 * reason to lose the rest of a turn.
 */
async function stream<T>(
  response: Response,
  onEvent: (event: T) => void,
): Promise<void> {
  if (!response.ok || !response.body) {
    throw new Error((await response.text()).trim() || tx('请求失败：{status}', 'the request failed: {status}', { status: response.status }));
  }

  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = '';

  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    const blocks = buffer.split('\n\n');
    buffer = blocks.pop() ?? '';
    for (const block of blocks) {
      const line = block.split('\n').find((candidate) => candidate.startsWith('data:'));
      if (!line) continue;
      try {
        onEvent(JSON.parse(line.slice(5).trim()) as T);
      } catch {
        // One unreadable frame is not a reason to lose the rest of the turn.
      }
    }
  }
}

/** POST /api/chat and hand every server-sent event to `onEvent` as it lands. */
export async function chat(
  text: string,
  onEvent: (event: ChatEvent) => void,
  signal: AbortSignal,
): Promise<void> {
  const response = await fetch('/api/chat', {
    method: 'POST',
    signal,
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ text }),
  });
  await stream<ChatEvent>(response, onEvent);
}

/**
 * POST /api/chat/new: forget the conversation on the server too.
 *
 * The page can empty itself, but the transcript the model carries is the server's, and a
 * question asked after this starts from the briefing alone.
 */
export async function forget(): Promise<void> {
  const response = await fetch('/api/chat/new', { method: 'POST' });
  await read(response);
}

/**
 * POST /api/voice: the recording itself, raw. The server does the listening and answers in the
 * same event dialect as `/api/chat`, with `heard` first and an optional `audio` frame at the end.
 */
export async function voice(
  recording: Blob,
  onEvent: (event: ChatEvent) => void,
  signal: AbortSignal,
): Promise<void> {
  const response = await fetch('/api/voice', {
    method: 'POST',
    signal,
    headers: { 'content-type': recording.type || 'audio/webm' },
    body: recording,
  });
  await stream<ChatEvent>(response, onEvent);
}

/** POST /api/speak: one sentence in, one clip out. Used by the settings drawer's mouth test. */
export function speak(text: string) {
  return postJson<Spoken>('/api/speak', { text });
}

/**
 * POST /api/speak with `stream`, and hand the body to `onChunk` as it arrives.
 *
 * The response is bare `s16le`: the format is in `x-sample-rate` and `x-channels`, read before
 * the first sample, because a stream has no header of its own.
 */
export async function speakStream(
  text: string,
  onStart: (rate: number, channels: number) => void,
  onChunk: (pcm: Int16Array) => void,
  signal?: AbortSignal,
): Promise<void> {
  const response = await fetch('/api/speak', {
    method: 'POST',
    signal,
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ text, stream: true }),
  });
  if (!response.ok || !response.body) {
    throw new Error((await response.text()).trim() || tx('请求失败：{status}', 'the request failed: {status}', { status: response.status }));
  }
  const rate = Number(response.headers.get('x-sample-rate') ?? 24000) || 24000;
  const channels = Number(response.headers.get('x-channels') ?? 1) || 1;
  onStart(rate, channels);

  const reader = response.body.getReader();
  // A sample is two bytes and a chunk boundary does not respect that: the odd byte at the end
  // belongs to the next chunk, and dropping it is a click on every boundary.
  let carry = new Uint8Array(0);
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    if (!value) continue;
    const joined = new Uint8Array(carry.length + value.length);
    joined.set(carry, 0);
    joined.set(value, carry.length);
    const even = joined.length - (joined.length % 2);
    carry = joined.slice(even);
    if (even) onChunk(new Int16Array(joined.buffer.slice(0, even)));
  }
}

/**
 * GET /api/play: the duck's mouth, as it is made.
 *
 * A plain SSE stream that stays open for the session. It is not a turn — it is whatever comes out
 * of the robot's own speaker — so it has no `done` frame; the stream simply ends.
 */
export async function playStream(
  onEvent: (event: PlayEvent) => void,
  signal: AbortSignal,
): Promise<void> {
  const response = await fetch('/api/play', {
    signal,
    headers: { accept: 'text/event-stream' },
  });
  await stream<PlayEvent>(response, onEvent);
}

/** GET /api/heard: what the daemon's ears make of the microphone stream this page uploads. */
export async function heardStream(
  onEvent: (event: HeardEvent) => void,
  signal: AbortSignal,
): Promise<void> {
  const response = await fetch('/api/heard', {
    signal,
    headers: { accept: 'text/event-stream' },
  });
  await stream<HeardEvent>(response, onEvent);
}

/**
 * The socket that carries the room to the panel: `/api/mic.ws?rate=16000&session=<id>`.
 *
 * A socket rather than one POST per block because the browser allows six connections per host and
 * the panel spends them on two pictures, the relay and the polling. Blocks waiting for a slot
 * arrive late, the queue overflows, and the audio that reaches the ears has holes in it — which
 * recognition hears as the wrong words.
 */
export function micSocket(session: string): string {
  const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
  return `${scheme}://${location.host}/api/mic.ws?rate=16000&session=${encodeURIComponent(session)}`;
}
