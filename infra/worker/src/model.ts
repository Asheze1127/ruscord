import {
  type Peer,
  type State,
  type Track,
  type Subscription,
  type Env,
  month,
  names,
  options,
  rooms,
  ensure,
} from "./schema.js";

const kbps = (track?: Track) => (track?.kind === "screen" ? 4000 : 128);
const owner = (s: State, session: string) => s.sessions.find((v) => v.session === session)?.device_id;
export function count(s: State, id: string) {
  const pending = s.intents.filter((i) => i.id === id).map((i) => i.device_id);
  const active = s.subs.filter((v) => v.track_id === id && v.active).map((v) => owner(s, v.session));
  return new Set([...pending, ...active]).size;
}
export function snapshot(s: State) {
  const live = s.tracks
    .filter((t) => t.ready)
    .map(({ id, kind, owner_device_id, room_id }) => ({
      id,
      kind,
      owner_device_id,
      room_id,
      waiting: false,
    }));
  const waiting = s.announcements.map((a) => ({ ...a, kind: "screen", waiting: true }));
  return {
    revision: s.revision,
    rooms: rooms.map((room_id) => ({
      room_id,
      name: names[room_id],
      members: s.peers
        .filter((p) => p.room_id === room_id)
        .map(({ device_id, mute, deafen }) => {
          const d = s.devices.find((d) => d.device_id === device_id);
          ensure(d, 503, "BAD_PRESENCE");
          return { member_id: d.member_id, display_name: d.display_name, device_id, mute, deafen };
        }),
      tracks: [...live, ...waiting]
        .filter((t) => t.room_id === room_id)
        .map((t) => ({
          id: t.id,
          kind: t.kind,
          owner_device_id: t.owner_device_id,
          waiting: t.waiting,
          viewers: count(s, t.id),
        })),
    })),
  };
}

export function detach(s: State, published: readonly Track[], received: readonly Subscription[]) {
  const trackOf = (v: Subscription) => s.tracks.find((t) => t.id === v.track_id);
  const withdrawn = published.some((t) => t.kind === "screen")
    ? s.tracks.filter(
        (t) =>
          published.includes(t) ||
          (t.kind === "screen_audio" &&
            published.some((p) => p.kind === "screen" && p.owner_device_id === t.owner_device_id)),
      )
    : published;
  const stopped = s.subs.filter(
    (v) =>
      withdrawn.some((t) => t.id === v.track_id) ||
      received.includes(v) ||
      (trackOf(v)?.kind === "screen_audio" &&
        received.some((r) => owner(s, r.session) === owner(s, v.session) && trackOf(r)?.kind === "screen")),
  );
  const pending = [
    ...s.pending,
    ...withdrawn.map((t) => ({ session: t.session, mid: t.mid, kbps: kbps(t) })),
    ...stopped.map((v) => ({ session: v.session, mid: v.mid, kbps: kbps(trackOf(v)) })),
  ];
  // The owner may close its dedicated screen session between publish and ready.
  const abandoned = s.announcements.filter((a) =>
    withdrawn.some((t) => t.kind === "screen" && t.owner_device_id === a.owner_device_id),
  );
  const intents = s.intents.filter(
    (i) =>
      !abandoned.some((a) => a.id === i.id) &&
      !withdrawn.some((t) => t.id === i.id) &&
      !stopped.some((v) => v.track_id === i.id && owner(s, v.session) === i.device_id),
  );
  return {
    ...s,
    pending,
    announcements: s.announcements.filter((a) => !abandoned.includes(a)),
    intents,
    tracks: s.tracks.filter((t) => !withdrawn.includes(t)),
    subs: s.subs.filter((v) => !stopped.includes(v)),
  };
}
export function closeSessions(s: State, ids: readonly string[]): State {
  const tracks = s.tracks.filter((t) => ids.includes(t.session));
  const subs = s.subs.filter((v) => ids.includes(v.session));
  return { ...detach(s, tracks, subs), sessions: s.sessions.filter((v) => !ids.includes(v.session)) };
}
export function depart(s: State, id: string, keep?: Peer): State {
  const cleaned = closeSessions(
    s,
    s.sessions.filter((v) => v.device_id === id).map((v) => v.session),
  );
  const peers = cleaned.peers.filter((p) => p.device_id !== id);
  const intents = cleaned.intents.filter(
    (i) => i.device_id !== id && !s.announcements.some((a) => a.id === i.id && a.owner_device_id === id),
  );
  const announcements = cleaned.announcements.filter((a) => a.owner_device_id !== id);
  return { ...cleaned, announcements, intents, peers: keep ? [...peers, keep] : peers };
}
export function remember(s: State, peer: Peer, id: string): State {
  const seen = [...peer.seen.slice(-63), id];
  return { ...s, peers: s.peers.map((p) => (p.device_id === peer.device_id ? { ...p, seen } : p)) };
}
export function alive(s: State, p: Peer, now: number) {
  return (
    now - p.last_seen < 90_000 &&
    s.devices.some((d) => d.device_id === p.device_id && d.access_until > now && d.revoked_at === null)
  );
}
function account(s: State, now: number, env: Env): State {
  const cfg = options(env);
  const current = month(now),
    prev = s.meter;
  const start = current === prev.month ? prev.at : Date.parse(current + "-01T00:00:00Z");
  // Count at a provisioned ceiling, not publisher-reported bandwidth. Include TURN headroom and unconfirmed closures.
  const sum =
    s.subs.reduce((n, v) => n + kbps(s.tracks.find((t) => t.id === v.track_id)), 0) +
    s.pending.reduce((n, c) => n + c.kbps, 0) +
    s.tracks.reduce((n, t) => n + kbps(t), 0);
  const bytes = (current === prev.month ? prev.bytes : 0) + Math.ceil((sum * Math.max(0, now - start)) / 8);
  const meter = {
    month: current,
    at: Math.max(now, start),
    bytes,
    warning: bytes >= cfg.warn,
    limited: bytes >= cfg.limit,
  };
  if (meter.warning && (!prev.warning || prev.month !== current))
    console.warn("community.cost_warning", current, bytes);
  if (meter.limited && (!prev.limited || prev.month !== current))
    console.warn("community.cost_limit", current, bytes);
  if (bytes < cfg.limit * 0.9) return { ...s, meter };
  const shut = detach(
    s,
    s.tracks.filter((t) => t.kind !== "mic"),
    [],
  );
  return { ...shut, meter, intents: [], announcements: [] };
}
export function maintain(s: State, now: number, env: Env) {
  const metered = account(s, now, env);
  const valid = metered.peers
    .filter((p) => !alive(metered, p, now))
    .reduce((v, p) => depart(v, p.device_id), metered);
  const cleaned = detach(
    valid,
    [],
    valid.subs.filter((v) => !v.active && v.expires_at <= now),
  );
  return {
    ...cleaned,
    devices: cleaned.devices.filter((d) => d.expires_at > now),
    invites: cleaned.invites.filter((i) => i.expires_at > now),
    intents: cleaned.intents.filter((i) => i.expires_at > now),
    buckets: cleaned.buckets.filter((b) => b.until > now),
  };
}
export function rate(s: State, key: string, limit: number, now: number) {
  const bucket = s.buckets.find((b) => b.key === key);
  ensure((bucket?.count ?? 0) < limit, 429, "RATE_LIMIT");
  ensure(bucket || s.buckets.length < 1024, 429, "BUSY");
  const item = { key, count: (bucket?.count ?? 0) + 1, until: bucket?.until ?? now + 60_000 };
  return { ...s, buckets: [...s.buckets.filter((b) => b !== bucket), item] };
}
