import {
  type State,
  type Data,
  type Session,
  type Peer,
  type Track,
  type Env,
  type Result,
  ensure,
  options,
  text,
} from "./schema.js";
import { closeSessions, detach, remember, rate, maintain } from "./model.js";
import { create, exchange, negotiated, turn, turnTtl } from "./upstream.js";

function sdp(value: unknown) {
  ensure(
    typeof value === "string" && value.startsWith("v=0") && !value.includes("\0") && value.length <= 60_000,
  );
  return value;
}
function offer(data: Data, mid: string, kind: Track["kind"]) {
  const raw = sdp(data.sdp);
  const sections = raw
    .split(/\r?\nm=/)
    .slice(1)
    .filter((m) => m.split(/\r?\n/).includes("a=mid:" + mid));
  const media = kind === "screen" ? "video " : "audio ";
  ensure(sections.length === 1 && sections[0]?.startsWith(media), 400, "INVALID_MEDIA_KIND");
  return raw;
}
function trackID(data: Data) {
  ensure(Array.isArray(data.track_ids) && data.track_ids.length === 1);
  return text(data.track_ids[0]);
}
function announce(s: State, peer: Peer): Result {
  const { device_id, room_id } = peer;
  ensure(room_id, 403, "JOIN_FIRST");
  ensure(
    !s.tracks.some((t) => t.room_id === room_id && t.kind === "screen") &&
      !s.announcements.some((a) => a.room_id === room_id),
    409,
    "SHARE_BUSY",
  );
  const id = crypto.randomUUID();
  return {
    next: { ...s, announcements: [...s.announcements, { id, room_id, owner_device_id: device_id }] },
    body: { track_id: id },
  };
}
function watch(s: State, peer: Peer, data: Data, now: number): Result {
  const id = text(data.track_id);
  const { device_id, room_id } = peer;
  const item =
    s.announcements.find((a) => a.id === id) ?? s.tracks.find((t) => t.id === id && t.kind === "screen");
  ensure(item && item.room_id === room_id, 403, "INVALID_SCREEN");
  ensure(typeof data.watch === "boolean");
  const owner = item.owner_device_id === device_id;
  if (owner) {
    ensure(!data.watch && s.announcements.includes(item), 409, "INVALID_INTENT");
    const intents = s.intents.filter((i) => i.id !== id);
    return {
      next: { ...s, intents, announcements: s.announcements.filter((a) => a.id !== id) },
      body: { ok: true },
    };
  }
  const intents = s.intents.filter((i) => i.device_id !== device_id || i.id !== id);
  return {
    next: {
      ...s,
      intents: data.watch ? [...intents, { id, device_id, expires_at: now + 30_000 }] : intents,
    },
    body: { ok: true },
  };
}

function publication(s: State, target: Session, data: Data): Track {
  const { session, room_id, device_id } = target;
  const { kind } = data;
  const mid = text(data.mid);
  ensure(kind === "screen" || kind === "screen_audio" || kind === "mic");
  ensure(
    !s.subs.some((v) => v.session === session && v.mid === mid) &&
      !s.tracks.some(
        (t) =>
          (t.session === session && t.mid === mid) || (t.owner_device_id === device_id && t.kind === kind),
      ),
    409,
    "DUPLICATE_TRACK",
  );
  const screen = s.tracks.find((t) => t.room_id === room_id && t.kind === "screen");
  if (kind === "screen")
    ensure(
      !screen && !s.announcements.some((a) => a.room_id === room_id && a.owner_device_id !== device_id),
      409,
      "SHARE_BUSY",
    );
  if (kind === "screen_audio") ensure(screen?.owner_device_id === device_id, 409, "MISSING_SCREEN");
  ensure(data.defer === undefined || typeof data.defer === "boolean");
  if (kind === "screen_audio" && data.defer !== true) ensure(screen?.ready, 409, "SCREEN_NOT_READY");
  return {
    session,
    room_id,
    owner_device_id: device_id,
    kind,
    mid,
    id: crypto.randomUUID(),
    generation: s.revision + 1,
    ready: data.defer !== true,
  };
}
async function publish(env: Env, s: State, target: Session, data: Data): Promise<Result> {
  const track = publication(s, target, data);
  const { session, id, mid, kind } = track;
  const raw = offer(data, mid, kind);
  const result = await exchange(env, session, "tracks/new", {
    sessionDescription: { type: "offer", sdp: raw },
    tracks: [{ location: "local", mid, trackName: id }],
  });
  const answer = negotiated(result, "answer");
  ensure(answer.mid === mid, 503, "BAD_MID");
  const staged = { ...s, tracks: [...s.tracks, track] };
  return { next: track.ready ? reveal(staged, track) : staged, body: { sdp: answer.sdp, track_id: id } };
}
function reveal(s: State, track: Track): State {
  const { id, kind, owner_device_id } = track;
  if (kind === "screen_audio")
    ensure(
      s.tracks.some((t) => t.kind === "screen" && t.owner_device_id === owner_device_id && t.ready),
      409,
      "SCREEN_NOT_READY",
    );
  const prev =
    kind === "screen" ? s.announcements.find((a) => a.owner_device_id === owner_device_id) : undefined;
  const announcements = s.announcements.filter((a) => a !== prev);
  const intents = s.intents.map((i) => (i.id === prev?.id ? { ...i, id } : i));
  return {
    ...s,
    announcements,
    intents,
    tracks: s.tracks.map((t) => (t === track ? { ...t, ready: true } : t)),
  };
}
async function subscribe(env: Env, s: State, target: Session, data: Data, now: number): Promise<Result> {
  const { session, room_id, device_id } = target;
  const id = trackID(data);
  const track = s.tracks.find((t) => t.id === id);
  ensure(
    track?.ready && track.room_id === room_id && track.owner_device_id !== device_id,
    403,
    "TRACK_FORBIDDEN",
  );
  const mine = s.sessions.filter((v) => v.device_id === device_id).map((v) => v.session);
  const subs = s.subs.filter((v) => mine.includes(v.session));
  ensure(!subs.some((v) => v.track_id === id), 409, "ALREADY_SUBSCRIBED");
  if (track.kind === "screen_audio") {
    const screen = s.tracks.find((t) => t.kind === "screen" && t.owner_device_id === track.owner_device_id);
    ensure(
      subs.some((v) => v.active && v.track_id === screen?.id),
      403,
      "WATCH_FIRST",
    );
  }
  const result = await exchange(env, session, "tracks/new", {
    tracks: [{ location: "remote", sessionId: track.session, trackName: id }],
  });
  const { sdp, mid } = negotiated(result, "offer");
  const item = { session, mid, track_id: id, active: false, expires_at: now + 30_000 };
  return { next: { ...s, subs: [...s.subs, item] }, body: { sdp, mid } };
}
async function answer(env: Env, s: State, target: Session, data: Data): Promise<Result> {
  const { session, device_id } = target;
  const pending = s.subs.find((v) => v.session === session && !v.active);
  ensure(pending, 409, "NO_OFFER");
  await exchange(env, session, "renegotiate", {
    sessionDescription: { type: "answer", sdp: sdp(data.sdp) },
  });
  const subs = s.subs.map((v) => (v === pending ? { ...v, active: true } : v));
  const intents = s.intents.filter((i) => i.device_id !== device_id || i.id !== pending.track_id);
  return { next: { ...s, subs, intents }, body: { ok: true } };
}

function unsubscribe(s: State, target: Session, data: Data): Result {
  const id = trackID(data);
  const tracks = s.tracks.filter((t) => t.id === id && t.session === target.session);
  const subs = s.subs.filter((v) => v.track_id === id && v.session === target.session);
  ensure(tracks.length + subs.length === 1, 403, "TRACK_FORBIDDEN");
  return { next: detach(s, tracks, subs), body: { ok: true } };
}
async function route(
  env: Env,
  s: State,
  peer: Peer,
  action: string,
  data: Data,
  now: number,
): Promise<Result> {
  const { device_id, room_id } = peer;
  const session = action === "close" ? text(data.session) : null;
  if (session) {
    const active = s.sessions.find((v) => v.session === session);
    ensure(!active || active.device_id === device_id, 403, "NOT_OWNER");
    return { next: closeSessions(s, [session]), body: { ok: true } };
  }
  ensure(room_id, 403, "JOIN_FIRST");
  if (
    action !== "unsubscribe" &&
    action !== "renegotiate" &&
    !(action === "watch" && data.watch === false)
  ) {
    ensure(!s.meter.limited, 429, "BUDGET_EXHAUSTED");
    if (action === "announce" || action === "watch" || (action === "publish" && data.kind !== "mic"))
      ensure(s.meter.bytes < options(env).limit * 0.9, 429, "VIDEO_BUDGET");
  }
  if (action === "announce") return announce(s, peer);
  if (action === "watch") return watch(s, peer, data, now);
  if (action === "turn") {
    ensure(data.room_id === undefined || data.room_id === room_id, 403, "NOT_IN_ROOM");
    // Reserve one 10-person VC relay at the audio ceiling for the credential lifetime.
    // Media subscriptions and publishers are accounted independently, including video.
    const bytes = s.meter.bytes + (turnTtl * 10 * 128000) / 8;
    ensure(bytes < options(env).limit, 429, "BUDGET_EXHAUSTED");
    const limited = rate(s, "turn:" + device_id, 4, now);
    const next = maintain({ ...limited, meter: { ...s.meter, bytes } }, now, env);
    return { next, body: await turn(env) };
  }
  if (action === "session") {
    ensure(data.room_id === room_id, 403, "NOT_IN_ROOM");
    ensure(s.sessions.filter((v) => v.device_id === device_id).length < 16, 409, "SESSION_LIMIT");
    const fresh = await create(env);
    return {
      next: { ...s, sessions: [...s.sessions, { session: fresh, room_id, device_id }] },
      body: { session: fresh },
    };
  }
  const target = s.sessions.find(
    (v) => v.session === data.session && v.device_id === device_id && v.room_id === room_id,
  );
  ensure(target, 403, "NOT_OWNER");
  if (action === "ready") {
    const track = s.tracks.find((t) => t.id === data.track_id && t.session === target.session);
    ensure(track, 403, "NOT_OWNER");
    return { next: reveal(s, track), body: { ok: true } };
  }
  if (action === "unsubscribe") return unsubscribe(s, target, data);
  if (action === "renegotiate") return answer(env, s, target, data);
  ensure(!s.subs.some((v) => v.session === target.session && !v.active), 409, "ANSWER_REQUIRED");
  if (action === "publish") return publish(env, s, target, data);
  if (action === "subscribe") return subscribe(env, s, target, data, now);
  ensure(false, 400, "UNKNOWN_OPERATION");
}
export async function rtc(env: Env, s: State, device: string, action: string, data: Data, now: number) {
  const peer = s.peers.find((p) => p.device_id === device);
  ensure(peer, 403, "SOCKET_REQUIRED");
  const id = text(data.request_id);
  if (peer.seen.includes(id) && action === "close") return { next: s, body: { ok: true } };
  ensure(!peer.seen.includes(id), 409, "DUPLICATE_REQUEST");
  ensure(s.pending.length < 100 || action === "close" || action === "unsubscribe", 503, "CLOSING");
  const result = await route(env, s, peer, action, data, now);
  return { ...result, next: remember(result.next, peer, id) };
}
