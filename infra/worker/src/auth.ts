import { type State, type Device, type Data, type Env, type Result, ensure, text } from "./schema.js";
import { depart } from "./model.js";

const hex = (bytes: Uint8Array) => Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
const random = () => hex(crypto.getRandomValues(new Uint8Array(32)));
const digest = async (value: string) =>
  hex(new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value))));
const tokenPattern = /^[0-9a-f]{64}$/;
function token(value: unknown, status = 401): string {
  ensure(typeof value === "string" && tokenPattern.test(value), status, "INVALID_TOKEN");
  return value;
}
const bearer = (request: Request) =>
  token(request.headers.get("Authorization")?.match(/^Bearer (.+)$/i)?.[1]);
export async function authorize(request: Request, state: State, now: number) {
  const hash = await digest(bearer(request));
  const device = state.devices.find(
    (d) => d.access_hash === hash && d.access_until > now && d.revoked_at === null,
  );
  ensure(device, 401, "AUTH_REQUIRED");
  return device;
}
async function rotate(
  state: State,
  device: Pick<Device, "device_id" | "member_id" | "display_name" | "created_at">,
  now: number,
): Promise<Result> {
  const access = random(),
    refresh = random();
  const nextDevice: Device = {
    ...device,
    access_hash: await digest(access),
    access_until: now + 900_000,
    refresh_hash: await digest(refresh),
    expires_at: now + 30 * 86400_000,
    revoked_at: null,
  };
  return {
    next: {
      ...state,
      devices: [...state.devices.filter((d) => d.device_id !== device.device_id), nextDevice],
    },
    body: { access, refresh, device_id: device.device_id, member_id: device.member_id },
  };
}
export async function refresh(state: State, data: Data, now: number) {
  const hash = await digest(token(data.refresh));
  const device = state.devices.find(
    (d) => d.refresh_hash === hash && d.expires_at > now && d.revoked_at === null,
  );
  ensure(device, 401, "INVALID_REFRESH");
  return rotate(state, device, now);
}
export async function redeem(state: State, data: Data, now: number) {
  const name = text(data.display_name, /^[^\p{Cc}\p{Cf}\p{Cs}\p{Zl}\p{Zp}]+$/u)
    .normalize("NFC")
    .trim();
  ensure(name.length > 0 && Array.from(name).length <= 32);
  const hash = await digest(token(data.invite, 403));
  const invite = state.invites.find(
    (i) => i.invite_hash === hash && i.expires_at > now && i.remaining_uses > 0,
  );
  ensure(invite, 403, "INVALID_INVITE");
  const invites = state.invites.filter((i) => i !== invite);
  return rotate(
    { ...state, invites },
    { device_id: crypto.randomUUID(), member_id: crypto.randomUUID(), display_name: name, created_at: now },
    now,
  );
}
export async function admin(
  request: Request,
  env: Env,
  state: State,
  action: string,
  data: Data,
  now: number,
): Promise<Result> {
  // Both inputs are fixed-length, high entropy credentials. Compare hashes, never prefixes of credentials.
  const hash = await digest(bearer(request));
  ensure(
    env.ADMIN_TOKEN && tokenPattern.test(env.ADMIN_TOKEN) && hash === (await digest(env.ADMIN_TOKEN)),
    401,
    "ADMIN_REQUIRED",
  );
  switch (action) {
    case "invites": {
      ensure(state.invites.length + state.devices.length < 256, 409, "COMMUNITY_FULL");
      const invite = random();
      const item = { invite_hash: await digest(invite), expires_at: now + 86400_000, remaining_uses: 1 };
      return {
        next: { ...state, invites: [...state.invites, item] },
        body: { invite, expires_at: item.expires_at },
      };
    }
    case "invites/revoke": {
      const hash = await digest(token(data.invite, 400));
      return {
        next: { ...state, invites: state.invites.filter((i) => i.invite_hash !== hash) },
        body: { ok: true },
      };
    }
    case "devices/revoke": {
      const id = text(data.device_id);
      ensure(
        state.devices.some((d) => d.device_id === id),
        400,
        "UNKNOWN_DEVICE",
      );
      const devices = state.devices.map((d) =>
        d.device_id === id ? { ...d, revoked_at: now, access_hash: "", refresh_hash: "" } : d,
      );
      return { next: depart({ ...state, devices }, id), body: { ok: true } };
    }
    case "usage":
      return { next: state, body: { ...state.meter, unconfirmed_closes: state.pending.length } };
    default:
      ensure(false, 400, "UNKNOWN_ACTION");
  }
}
