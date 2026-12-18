import { type Data, type Env, type State, ensure, record, Problem } from "./schema.js";

function trustedId(id: unknown): string {
  ensure(typeof id === "string" && /^[a-zA-Z0-9_-]{1,128}$/.test(id), 503, "INVALID_UPSTREAM_ID");
  return id;
}
async function call(path: string, secret: string | undefined, method: string, body?: Data) {
  ensure(secret, 503, "MISSING_CREDENTIAL");
  let stage = "fetch", status = 0;
  try {
    const response = await fetch("https://rtc.live.cloudflare.com/v1/" + path, {
      method,
      redirect: "error",
      signal: AbortSignal.timeout(4500),
      headers: { Authorization: "Bearer " + secret, "Content-Type": "application/json" },
      body: body ? JSON.stringify(body) : undefined,
    });
    status = response.status;
    stage = "http";
    if (path.endsWith("/tracks/close") && response.status === 410) return { gone: true };
    ensure(response.ok);
    stage = "response";
    const result = record(await response.json());
    ensure(!result.errorCode);
    if (result.tracks !== undefined && !path.endsWith("/tracks/close"))
      ensure(Array.isArray(result.tracks) && result.tracks.every((t) => !record(t).errorCode));
    return result;
  } catch (err) {
    const kind = err instanceof Error ? err.name : "unknown";
    console.warn("pico.realtime_failure", JSON.stringify({ operation: path.startsWith("turn/") ? "turn" : "sfu", stage, status, kind }));
    throw new Problem(503, "REALTIME_UNAVAILABLE");
  }
}
const base = (env: Env) => "apps/" + trustedId(env.SFU_APP_ID) + "/sessions/";
export async function create(env: Env) {
  return trustedId((await call(base(env) + "new", env.SFU_APP_SECRET, "POST")).sessionId);
}
export const turnTtl = 3 * 60 * 60;
export async function turn(env: Env) {
  const path = "turn/keys/" + trustedId(env.TURN_KEY_ID) + "/credentials/generate-ice-servers";
  const { iceServers } = await call(path, env.TURN_KEY_SECRET, "POST", { ttl: turnTtl });
  ensure(Array.isArray(iceServers) && iceServers.length > 0, 503, "BAD_ICE");
  return { iceServers };
}
export async function exchange(
  env: Env,
  session: string,
  action: "tracks/new" | "renegotiate" | "tracks/close",
  data: Data,
) {
  const method = action === "tracks/new" ? "POST" : "PUT";
  return call(base(env) + trustedId(session) + "/" + action, env.SFU_APP_SECRET, method, data);
}
export function negotiated(response: Data, type: "offer" | "answer") {
  const description = record(response.sessionDescription);
  ensure(
    description.type === type && typeof description.sdp === "string" && description.sdp.length > 0,
    503,
    "BAD_NEGOTIATION",
  );
  ensure(Array.isArray(response.tracks) && response.tracks.length === 1, 503, "MISSING_TRACK");
  const { mid } = record(response.tracks[0]);
  ensure(typeof mid === "string" && /^[a-zA-Z0-9._:-]{1,96}$/.test(mid), 503, "BAD_MID");
  return { sdp: description.sdp, mid };
}
// Pending closures are committed before I/O. Retry unconfirmed entries on the next alarm.
export async function flush(s: State, env: Env): Promise<State> {
  const sessions = [...new Set(s.pending.map((c) => c.session))].slice(0, 12);
  const retry = await Promise.all(
    sessions.map(async (session) => {
      const group = s.pending.filter((c) => c.session === session);
      const tracks = group.map(({ mid }) => ({ mid }));
      try {
        const result = await exchange(env, session, "tracks/close", { tracks, force: true });
        if (result.gone === true) return [];
        const confirmed = result.tracks;
        ensure(Array.isArray(confirmed));
        const stillOpen = group.filter(
          (t) =>
            !confirmed.some((c) => {
              const info = record(c);
              return (
                info.mid === t.mid &&
                (info.errorCode === undefined || info.errorCode === "close_track_error")
              );
            }),
        );
        if (stillOpen.length) console.warn("community.close_pending");
        return stillOpen;
      } catch {
        console.warn("community.close_pending");
        return group;
      }
    }),
  );
  return { ...s, pending: [...s.pending.filter((c) => !sessions.includes(c.session)), ...retry.flat()] };
}
