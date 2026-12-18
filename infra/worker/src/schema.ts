export interface Env {
  readonly WEB_ORIGIN?: string;
  readonly ADMIN_TOKEN?: string;
  readonly SFU_APP_ID?: string;
  readonly SFU_APP_SECRET?: string;
  readonly TURN_KEY_ID?: string;
  readonly TURN_KEY_SECRET?: string;
  readonly MAX_MEMBERS?: string;
  readonly WARN_GB?: string;
  readonly LIMIT_GB?: string;
  readonly COMMUNITY: { getByName(name: string): { fetch(request: Request): Promise<Response> } };
}
// Structural subset of the Workers hibernation and SQLite-backed storage APIs.
export interface Socket {
  send(raw: string): void;
  close(code?: number, reason?: string): void;
  serializeAttachment(value: Binding): void;
  deserializeAttachment(): unknown;
}
export interface Context {
  readonly storage: {
    get<T>(key: string): Promise<T | undefined>;
    put(key: string, value: State): Promise<void>;
    getAlarm(): Promise<number | null>;
    setAlarm(timestamp: number): Promise<void>;
  };
  acceptWebSocket(ws: Socket): void;
  getWebSockets(): Socket[];
  blockConcurrencyWhile<T>(fn: () => Promise<T>): Promise<T>;
}
export type Binding = Readonly<{ device_id: string; epoch: string }>;
export type Peer = Binding &
  Readonly<{
    room_id: Room | null;
    mute: boolean;
    deafen: boolean;
    last_seen: number;
    seen: readonly string[];
  }>;
export type Device = Readonly<{
  device_id: string;
  member_id: string;
  display_name: string;
  created_at: number;
  revoked_at: number | null;
  access_hash: string;
  access_until: number;
  refresh_hash: string;
  expires_at: number;
}>;
type Invite = Readonly<{ invite_hash: string; expires_at: number; remaining_uses: number }>;
export type Session = Readonly<{ session: string; device_id: string; room_id: Room }>;
export type Track = Readonly<{
  id: string;
  owner_device_id: string;
  room_id: Room;
  kind: "mic" | "screen" | "screen_audio";
  mid: string;
  session: string;
  generation: number;
  ready: boolean;
}>;
export type Subscription = Readonly<{
  session: string;
  track_id: string;
  mid: string;
  active: boolean;
  expires_at: number;
}>;
type Closure = Readonly<{ session: string; mid: string; kbps: number }>;
type Bucket = Readonly<{ key: string; until: number; count: number }>;
type Meter = Readonly<{ month: string; at: number; bytes: number; warning: boolean; limited: boolean }>;
export type State = Readonly<{
  revision: number;
  devices: readonly Device[];
  invites: readonly Invite[];
  peers: readonly Peer[];
  sessions: readonly Session[];
  announcements: readonly Readonly<{ id: string; owner_device_id: string; room_id: Room }>[];
  intents: readonly Readonly<{ id: string; device_id: string; expires_at: number }>[];
  tracks: readonly Track[];
  subs: readonly Subscription[];
  pending: readonly Closure[];
  buckets: readonly Bucket[];
  meter: Meter;
}>;
export const names = { lobby: "雑談", game: "ゲーム", work: "作業" } as const;
export type Room = keyof typeof names;
export const rooms = Object.keys(names) as Room[];
export const empty = (now: number): State => ({
  revision: 0,
  devices: [],
  invites: [],
  peers: [],
  sessions: [],
  announcements: [],
  intents: [],
  tracks: [],
  subs: [],
  pending: [],
  buckets: [],
  meter: { month: month(now), at: now, bytes: 0, warning: false, limited: false },
});
export const month = (now: number) => new Date(now).toISOString().slice(0, 7);
export type Data = Readonly<Record<string, unknown>>;
export type Result = Readonly<{ next: State; body: Data }>;
export function record(value: unknown): Data {
  ensure(typeof value === "object" && value !== null && !Array.isArray(value));
  return value as Data;
}
export function text(value: unknown, pattern = /^[A-Za-z0-9._:-]{1,96}$/): string {
  ensure(typeof value === "string" && pattern.test(value));
  return value;
}
export function room(value: unknown): Room {
  ensure(typeof value === "string" && Object.hasOwn(names, value));
  return value as Room;
}
export class Problem extends Error {
  readonly status: number;
  readonly code: string;
  constructor(status: number, code: string) {
    super(code);
    this.code = code;
    this.status = status;
  }
}
export function ensure(value: unknown, status = 400, code = "INVALID_INPUT"): asserts value {
  if (!value) throw new Problem(status, code);
}
export function failure(err: unknown, id: string) {
  const p = err instanceof Problem ? err : new Problem(503, "SERVICE_UNAVAILABLE");
  console.warn("community.error", p.status, p.code);
  return {
    status: p.status,
    body: { error: { code: p.code, message: p.code.toLowerCase().replaceAll("_", " "), request_id: id } },
  };
}
export const json = (value: unknown, status = 200) =>
  Response.json(value, { status, headers: { "Cache-Control": "no-store" } });
export function parse(raw: string): Data {
  try {
    return record(JSON.parse(raw));
  } catch {
    throw new Problem(400, "INVALID_JSON");
  }
}
export function options(env: Env) {
  const max = Number(env.MAX_MEMBERS ?? 10);
  const warn = Number(env.WARN_GB ?? 500) * 1e9;
  const limit = Number(env.LIMIT_GB ?? 700) * 1e9;
  ensure(
    Number.isInteger(max) && max >= 1 && max <= 10 && warn > 0 && warn < limit && limit <= 700e9,
    503,
    "BAD_CONFIG",
  );
  return { max, warn, limit };
}
