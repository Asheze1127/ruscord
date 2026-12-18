import { ORIGIN } from "./config.js";
import { TOKEN, ROOMS, wsTarget, requestPayload, rtcEvent, remoteMics, iceConfig, shortError } from "./protocol.js";

const $ = (id) => document.getElementById(id);
const key = "pico-web:v1:" + ORIGIN;
const events = new Map();
let account = load(), authWork = null, ws, connecting, heartbeat, snapshot, relay;
let call = null, busy = false;
const status = (message, error = false) => {
  $("status").textContent = message;
  $("status").classList.toggle("error", error);
};
const validAccount = (v) => v && TOKEN.test(v.refresh) && TOKEN.test(v.access) &&
  typeof v.device_id === "string" && typeof v.displayName === "string";
function load() {
  try {
    const v = JSON.parse(localStorage.getItem(key));
    return validAccount(v) ? v : null;
  } catch { return null; }
}
function save(v) {
  account = v;
  try { if (v) localStorage.setItem(key, JSON.stringify(v)); else localStorage.removeItem(key); } catch {}
}
async function api(path, body, access, signal) {
  const abort = new AbortController();
  const cancel = () => abort.abort(signal?.reason);
  signal?.addEventListener("abort", cancel, { once: true });
  if (signal?.aborted) cancel();
  const timer = setTimeout(() => abort.abort(new DOMException("API timeout", "TimeoutError")), 14000);
  try {
    const headers = { "Content-Type": "application/json" };
    if (access) headers.Authorization = "Bearer " + access;
    const res = await fetch(ORIGIN + "/v1/" + path, {
      method: "POST", credentials: "omit", cache: "no-store", redirect: "error",
      headers, body: requestPayload(body), signal: abort.signal,
    });
    const data = await res.json();
    if (!res.ok) throw Object.assign(new Error("Worker エラー: " + res.status), { code: data.error?.code });
    return data;
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener("abort", cancel);
  }
}
async function accessToken() {
  if (!account) throw new Error("招待コードで登録してください。");
  if (account.expires > Date.now() + 60_000) return account.access;
  if (authWork) return authWork;
  const original = account;
  const refresh = async () => {
    const shared = load();
    if (shared?.device_id === original.device_id && shared.expires > Date.now() + 60_000) {
      account = shared;
      return shared.access;
    }
    const data = await api("auth/refresh", { refresh: shared?.device_id === original.device_id ? shared.refresh : original.refresh });
    if (account?.device_id !== original.device_id) throw new Error("登録が変わりました。");
    const next = { ...data, displayName: original.displayName, expires: Date.now() + 850_000 };
    if (!validAccount(next)) throw new Error("登録情報を更新できません。");
    save(next);
    return next.access;
  };
  authWork = (navigator.locks ? navigator.locks.request(key, refresh) : refresh())
    .finally(() => { authWork = null; });
  return authWork;
}
const connected = () => ws?.readyState === WebSocket.OPEN;
function settle(id, error, value) {
  const pending = events.get(id);
  if (!pending) return;
  events.delete(id);
  clearTimeout(pending.timer);
  if (error) pending.reject(error); else pending.resolve(value);
}
function send(type, room, payload) {
  if (!connected()) throw new Error("通話サーバーとの接続がありません。");
  const event = rtcEvent(type, room, payload);
  ws.send(JSON.stringify(event));
  return event.request_id;
}
function command(type, room, payload) {
  return new Promise((resolve, reject) => {
    const id = send(type, room, payload);
    const timer = setTimeout(() => settle(id, new Error("部屋の応答がありません。")), 9500);
    events.set(id, { resolve, reject, timer });
  });
}
async function connect() {
  if (connected()) return;
  if (connecting) return connecting;
  connecting = (async () => {
    const current = account;
    const token = await accessToken();
    if (account?.device_id !== current?.device_id) return;
    const socket = new WebSocket(...wsTarget(ORIGIN, token));
    ws = socket;
    try {
      await new Promise((resolve, reject) => {
        const timer = setTimeout(() => reject(new Error("部屋一覧に接続できません。Worker の WEB_ORIGIN を確認してください。")), 10000);
        socket.addEventListener("message", (e) => {
          if (ws !== socket) return;
          let msg; try { msg = JSON.parse(e.data); } catch { return; }
          if (msg.v !== 1) return;
          if (msg.type === "error") settle(msg.request_id, Object.assign(new Error("部屋の操作に失敗しました。"), { code: msg.payload?.code }));
          if (msg.type !== "snapshot" || !Array.isArray(msg.payload?.rooms)) return;
          clearTimeout(timer);
          snapshot = msg.payload;
          settle(msg.request_id, null, snapshot);
          render();
          if (call?.published) syncRemote(call);
          resolve();
        });
        socket.addEventListener("close", () => {
          clearTimeout(timer);
          reject(new Error("部屋一覧に接続できません。Worker の WEB_ORIGIN を確認してください。"));
          if (ws !== socket) return;
          ws = null;
          clearInterval(heartbeat);
          for (const id of events.keys()) settle(id, new Error("接続が切れました。"));
          if (call) stopCall(call);
          snapshot = null;
          render();
          if (account) status("接続が切れました。「接続し直す」で戻れます。", true);
        });
      });
    } catch (e) {
      socket.close();
      throw e;
    }
    if (ws === socket) {
      clearInterval(heartbeat);
      heartbeat = setInterval(() => { if (connected()) send("ping", call?.room ?? null); }, 25000);
    }
  })().finally(() => { connecting = null; });
  return connecting;
}
async function rtc(c, route, body = {}) {
  const access = await accessToken();
  if (c.abort.signal.aborted) throw c.abort.signal.reason;
  return api("rtc/" + route, body, access, c.abort.signal);
}
function waitPC(pc, phase, signal) {
  const limit = phase === "gather" ? 6500 : 18000;
  return new Promise((resolve, reject) => {
    const events = ["icegatheringstatechange", "iceconnectionstatechange", "connectionstatechange"];
    const cleanup = () => {
      clearTimeout(timer);
      for (const event of events) pc.removeEventListener(event, check);
      signal.removeEventListener("abort", check);
    };
    const done = (error) => { cleanup(); if (error) reject(error); else resolve(); };
    const check = () => {
      if (signal.aborted) return done(signal.reason);
      if (phase === "gather" && pc.iceGatheringState === "complete") return done();
      if (["connected", "completed"].includes(pc.iceConnectionState) && phase === "connect") return done();
      if (["failed", "closed"].includes(pc.iceConnectionState)) return done(new Error("音声接続が失敗しました。"));
    };
    const timer = setTimeout(() => {
      if (phase === "gather" && pc.localDescription?.sdp.includes("a=candidate:")) return done();
      done(new Error("音声接続がタイムアウトしました。"));
    }, limit);
    for (const event of events) pc.addEventListener(event, check);
    signal.addEventListener("abort", check, { once: true });
    check();
  });
}
function registerAudio(c, mid, track) {
  const el = document.createElement("audio");
  el.autoplay = true;
  el.playsInline = true;
  el.srcObject = new MediaStream([track]);
  if (c.media.has(mid)) removeAudio(c, mid);
  $("audio").append(el);
  c.media.set(mid, el);
  const play = el.play();
  play?.catch(() => { if (call === c && c.media.has(mid)) $("play").hidden = false; });
}
function removeAudio(c, mid) {
  const element = c.media.get(mid);
  if (element) {
    element.pause();
    element.srcObject = null;
    element.remove();
    c.media.delete(mid);
  }
}
function syncRemote(c) {
  if (c.syncing || c !== call) return;
  c.syncing = true;
  void (async () => {
    try {
      while (call === c) {
        const wanted = new Set(remoteMics(snapshot, c.room, account.device_id).map((track) => track.id));
        for (const [id, mid] of c.remotes) {
          if (!wanted.has(id)) {
            removeAudio(c, mid);
            c.remotes.delete(id);
          }
        }
        const next = [...wanted].find((id) => !c.remotes.has(id));
        if (!next) break;
        let offer;
        try {
          offer = await rtc(c, "subscribe", { session: c.session, track_ids: [next] });
        } catch (e) {
          if (["TRACK_FORBIDDEN", "ALREADY_SUBSCRIBED"].includes(e.code) &&
            !remoteMics(snapshot, c.room, account.device_id).some((t) => t.id === next)) continue;
          throw e;
        }
        await c.pc.setRemoteDescription({ type: "offer", sdp: offer.sdp });
        await c.pc.setLocalDescription(await c.pc.createAnswer());
        await rtc(c, "renegotiate", { session: c.session, sdp: c.pc.localDescription.sdp });
        c.remotes.set(next, offer.mid);
      }
    } catch (e) {
      if (call === c) failCall(c, e);
    } finally { c.syncing = false; }
  })();
}
function stopCall(c) {
  if (call !== c) return;
  call = null;
  c.abort.abort(new DOMException("Call ended", "AbortError"));
  clearTimeout(c.lossTimer);
  c.pc?.close();
  c.stream?.getTracks().forEach((t) => t.stop());
  for (const mid of c.media.keys()) removeAudio(c, mid);
  $("play").hidden = true;
  render();
}
function notifyLeave(c) {
  if (connected()) try { send("leave", c.room, {}); } catch {}
}
function failCall(c, err) {
  notifyLeave(c);
  stopCall(c);
  status(shortError(err), true);
}
async function join(room) {
  if (busy || call || !account) return;
  if (!navigator.mediaDevices?.getUserMedia || !window.RTCPeerConnection) {
    status("SafariまたはChromeでHTTPSのページを開いてください。", true);
    return;
  }
  busy = true;
  const c = { room, abort: new AbortController(), remotes: new Map(), media: new Map(), muted: false };
  call = c;
  render();
  status("マイクを準備しています…");
  try {
    // Request media within the tap, especially important on iOS.
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true }, video: false,
    });
    if (call !== c) { stream.getTracks().forEach((t) => t.stop()); return; }
    c.stream = stream;
    await connect();
    if (call !== c) return;
    await command("join", room, { mute: false, deafen: false });
    status("音声サーバーに接続しています…");
    if (relay?.room !== room || relay.device !== account.device_id || relay.until < Date.now()) {
      const turn = await rtc(c, "turn", { room_id: room });
      relay = { room, device: account.device_id, until: Date.now() + 300_000, config: iceConfig(turn.iceServers) };
    }
    const { session } = await rtc(c, "session", { room_id: room });
    c.session = session;
    c.pc = new RTCPeerConnection(relay.config);
    c.pc.addEventListener("track", ({ transceiver, track }) => {
      if (call === c && track.kind === "audio") registerAudio(c, transceiver.mid, track);
    });
    c.pc.addEventListener("iceconnectionstatechange", () => {
      clearTimeout(c.lossTimer);
      if (call !== c) return;
      const state = c.pc.iceConnectionState;
      if (state === "failed") failCall(c, new Error("音声接続が切れました。もう一度入室してください。"));
      if (state === "disconnected") c.lossTimer = setTimeout(() => {
        if (call === c && c.pc.iceConnectionState === "disconnected")
          failCall(c, new Error("音声接続が切れました。もう一度入室してください。"));
      }, 8000);
    });
    const mic = stream.getAudioTracks()[0];
    mic.addEventListener("ended", () => {
      if (call === c) failCall(c, new Error("マイクの接続が切れました。もう一度入室してください。"));
    });
    const transceiver = c.pc.addTransceiver(mic, { direction: "sendonly", streams: [stream] });
    await c.pc.setLocalDescription(await c.pc.createOffer());
    await waitPC(c.pc, "gather", c.abort.signal);
    const pending = await rtc(c, "publish", {
      session, mid: transceiver.mid, kind: "mic", sdp: c.pc.localDescription.sdp, defer: true,
    });
    await c.pc.setRemoteDescription({ type: "answer", sdp: pending.sdp });
    await waitPC(c.pc, "connect", c.abort.signal);
    await rtc(c, "ready", { session, track_id: pending.track_id });
    c.published = true;
    syncRemote(c);
    status(ROOMS[room] + "に接続中");
  } catch (e) {
    if (call === c) failCall(c, e);
  } finally { busy = false; render(); }
}
function render() {
  $("welcome").hidden = !!account;
  $("directory").hidden = !account;
  $("retry").hidden = !account || connected();
  $("me").textContent = account ? account.displayName + " として参加" : "";
  for (const button of $("rooms").children) {
    const id = button.dataset.room;
    const count = snapshot?.rooms.find((room) => room.room_id === id)?.members.length;
    button.lastElementChild.textContent = (count ?? "–") + " 人";
    button.disabled = !!call || busy || !account;
  }
  $("active").hidden = !call;
  if (!call) return;
  $("active-room").textContent = ROOMS[call.room];
  $("mic").disabled = !call.published;
  $("mic").setAttribute("aria-pressed", String(call.muted));
  $("mic").textContent = call.muted ? "ミュート解除" : "マイクをミュート";
  const members = snapshot?.rooms.find((room) => room.room_id === call.room)?.members ?? [];
  const list = members.map((member) => {
    const li = document.createElement("li"), name = document.createElement("span"), state = document.createElement("span");
    name.textContent = member.display_name + (member.device_id === account?.device_id ? "（自分）" : "");
    state.textContent = member.deafen ? "消音" : member.mute ? "ミュート" : "通話中";
    li.append(name, state); return li;
  });
  $("members").replaceChildren(...list);
}
for (const [id, name] of Object.entries(ROOMS)) {
  const button = document.createElement("button");
  button.type = "button";
  button.dataset.room = id;
  const label = document.createElement("strong");
  label.textContent = name;
  button.append(label, document.createElement("span"));
  button.addEventListener("click", () => void join(id));
  $("rooms").append(button);
}
$("register").addEventListener("submit", async (e) => {
  e.preventDefault();
  const form = e.currentTarget;
  const submit = form.querySelector("button");
  const displayName = $("name").value.normalize("NFC").trim();
  const invite = $("invite").value.trim().toLowerCase();
  if (!TOKEN.test(invite) || !displayName || Array.from(displayName).length > 32) {
    status("表示名は32文字以内、招待コードは64文字で入力してください。", true);
    return;
  }
  submit.disabled = true;
  try {
    status("端末を登録しています…");
    const data = await api("invites/redeem", { invite, display_name: displayName });
    const next = { ...data, displayName, expires: Date.now() + 850_000 };
    if (!validAccount(next)) throw new Error("端末情報を読み込めません。");
    save(next);
    form.reset();
    render();
    await connect();
    status("部屋を選ぶとマイクがオンになります。");
  } catch (e) { status(shortError(e), true); }
  finally { submit.disabled = false; render(); }
});
$("signout").addEventListener("click", () => {
  if (!confirm("このブラウザからログアウトしますか？ 再登録には新しい招待コードが必要です。")) return;
  if (call) { notifyLeave(call); stopCall(call); }
  save(null);
  relay = null;
  const socket = ws;
  ws = null;
  socket?.close();
  clearInterval(heartbeat);
  snapshot = null;
  render();
  status("招待コードで再登録できます。");
});
$("retry").addEventListener("click", async () => {
  try {
    status("再接続しています…");
    await connect();
    status("部屋を選ぶとマイクがオンになります。");
  } catch (e) { status(shortError(e), true); }
  finally { render(); }
});
$("leave").addEventListener("click", () => {
  if (call) { notifyLeave(call); stopCall(call); }
  status("退室しました。");
});
$("mic").addEventListener("click", async () => {
  const c = call;
  if (!c?.published || $("mic").disabled) return;
  const mic = c.stream.getAudioTracks()[0];
  const prior = c.muted;
  c.muted = !prior;
  mic.enabled = !c.muted;
  render();
  $("mic").disabled = true;
  try { await command("mute_changed", c.room, { mute: c.muted }); }
  catch (e) {
    c.muted = prior;
    mic.enabled = !prior;
    status(shortError(e), true);
  } finally { render(); }
});
$("play").addEventListener("click", async () => {
  const c = call;
  if (!c) return;
  const results = await Promise.allSettled([...c.media.values()].map((a) => a.play()));
  $("play").hidden = results.every((value) => value.status === "fulfilled");
});
window.addEventListener("pagehide", () => {
  if (call) { notifyLeave(call); stopCall(call); }
  ws?.close();
});
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible" && connected()) send("ping", call?.room ?? null);
});
render();
if (!account) status("招待コードをお持ちの方は登録してください。");
else connect().then(() => {
  if (!call && connected()) status("部屋を選ぶとマイクがオンになります。");
}).catch((e) => { status(shortError(e), true); render(); });
