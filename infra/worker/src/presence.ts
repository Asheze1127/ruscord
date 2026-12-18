import {
  type State,
  type Peer,
  type Data,
  type Socket,
  type Binding,
  type Env,
  type Context,
  ensure,
  room,
  record,
  options,
  text,
} from "./schema.js";
import { snapshot, depart, remember } from "./model.js";

export function bound(s: State, ws: Socket) {
  const binding = ws.deserializeAttachment() as Binding | null;
  return binding && s.peers.find((p) => p.device_id === binding.device_id && p.epoch === binding.epoch);
}
function message(s: State, type: string, id: string, payload: unknown, room_id: string | null) {
  return JSON.stringify({ v: 1, type, request_id: id, room_id, revision: s.revision, payload });
}
function deliver(ws: Socket, data: string) {
  try {
    ws.send(data);
  } catch {
    console.warn("community.delivery_failed");
    ws.close(1011);
  }
}
export function emit(
  ws: Socket, s: State, type: string, id: string, payload: unknown, room_id: string | null = null,
) {
  deliver(ws, message(s, type, id, payload, room_id));
}

type Directory = ReturnType<typeof snapshot>;
// The directory is community-wide. Derive and encode the shared broadcast once
// per revision instead of rebuilding the same room diff for every connection.
function frames(s: State, id: string, previous: Directory, fresh: Directory) {
  const out: string[] = [];
  const push = (type: string, value: unknown, key: string) =>
    out.push(message(s, type, id, value, key));
  for (const current of fresh.rooms) {
    const key = current.room_id;
    const prev = previous.rooms.find((r) => r.room_id === key);
    if (!prev) continue;
    for (const v of current.members) {
      const p = prev.members.find((m) => m.device_id === v.device_id);
      if (!p || p.mute !== v.mute || p.deafen !== v.deafen)
        push(p ? "member_updated" : "member_joined", v, key);
    }
    for (const v of prev.members)
      if (!current.members.some((m) => m.device_id === v.device_id)) push("member_left", v, key);
    for (const v of current.tracks)
      if (!prev.tracks.some((m) => m.id === v.id)) push("track_added", v, key);
    for (const v of prev.tracks)
      if (!current.tracks.some((m) => m.id === v.id)) push("track_removed", v, key);
  }
  out.push(message(s, "snapshot", id, fresh, null));
  return out;
}
export function notify(ctx: Context, s: State, id: string, previous: Directory, fresh?: Directory) {
  let batch: string[] | undefined;
  for (const ws of ctx.getWebSockets()) {
    if (!bound(s, ws)) {
      ws.close(4001, "expired");
      continue;
    }
    if (!fresh) continue; // keep epoch checks even for quiet heartbeat revisions
    batch ??= frames(s, id, previous, fresh);
    for (const data of batch) deliver(ws, data);
  }
}
export function attach(s: State, id: string, now: number) {
  const peer: Peer = {
    device_id: id,
    epoch: crypto.randomUUID(),
    room_id: null,
    mute: true,
    deafen: false,
    last_seen: now,
    seen: [],
  };
  return { next: depart(s, id, peer), peer };
}
function update(s: State, p: Peer, msg: Data, env: Env): State {
  const payload = record(msg.payload ?? {});
  switch (msg.type) {
    case "ping":
      return s;
    case "leave":
      return depart(s, p.device_id, { ...p, room_id: null });
    case "join": {
      const room_id = room(msg.room_id);
      ensure(!s.meter.limited, 429, "BUDGET_EXHAUSTED");
      ensure(
        s.peers.filter((v) => v.room_id === room_id && v.device_id !== p.device_id).length <
          options(env).max,
        409,
        "ROOM_FULL",
      );
      const mute = payload.mute ?? true,
        deafen = payload.deafen ?? false;
      ensure(typeof mute === "boolean" && typeof deafen === "boolean");
      const joined = { ...p, room_id, mute, deafen };
      if (p.room_id !== room_id) return depart(s, p.device_id, joined);
      return { ...s, peers: s.peers.map((v) => (v === p ? joined : v)) };
    }
    case "deafen_changed":
    case "mute_changed": {
      ensure(p.room_id && msg.room_id === p.room_id, 403, "NOT_IN_ROOM");
      const key = msg.type === "mute_changed" ? "mute" : "deafen";
      const value = payload[key];
      ensure(typeof value === "boolean");
      return { ...s, peers: s.peers.map((v) => (v === p ? { ...v, [key]: value } : v)) };
    }
    default:
      ensure(false, 400, "UNKNOWN_EVENT");
  }
}
export function handle(s: State, p: Peer, msg: Data, env: Env, now: number) {
  ensure(msg.v === 1);
  const id = text(msg.request_id);
  if (p.seen.includes(id)) return s;
  const next = remember(update(s, p, msg, env), p, id);
  return {
    ...next,
    peers: next.peers.map((v) => (v.device_id === p.device_id ? { ...v, last_seen: now } : v)),
  };
}
