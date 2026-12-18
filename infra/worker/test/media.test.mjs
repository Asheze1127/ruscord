import { test } from "node:test";
import assert from "node:assert/strict";
import { harness, offer } from "./harness.mjs";

test("epoch fencing, duplicate join, mute/deafen, room capacity, move", async (t) => {
  const h = harness(t, { MAX_MEMBERS: "1" });
  const a = await h.join();
  const b = await h.join("Bob", "work");
  const r = await h.event(a.ws, "join", "work", { mute: false, deafen: false });
  assert.equal(r.type, "error");
  const changed = await h.event(a.ws, "mute_changed", "lobby", { mute: true }, "same");
  const dup = await h.event(a.ws, "mute_changed", "lobby", { mute: false }, "same");
  assert.equal(changed.revision, dup.revision);
  assert.equal(dup.payload.rooms[0].members[0].mute, true);
  await h.event(a.ws, "deafen_changed", "lobby", { deafen: true });
  assert.ok(b.ws.events.at(-1).payload.rooms[0].members[0].deafen);
  const ws = await h.connect(a);
  assert.ok(a.ws.closed);
  await h.event(ws, "join", "game", { mute: true, deafen: true });
  await h.close(a.ws);
  const r2 = await h.request("rooms", null, a.access);
  assert.equal(r2.rooms[1].members[0].device_id, a.device_id);
  await h.event(ws, "leave", "game");
  assert.equal(b.ws.events.at(-1).payload.rooms[1].members.length, 0);
});

test("room/session isolation, no arbitrary proxy, viewer count, detach cascade", async (t) => {
  const h = harness(t);
  const a = await h.join();
  const b = await h.join("Bob", "game");
  const sa = await h.session(a);
  const sb = await h.session(b, "game");
  const id = await h.publish(a, sa);
  const get = { session: sb, track_ids: [id] };
  await h.rtc(b, "subscribe", get, 403);
  await h.rtc(b, "close", { session: sa }, 403);
  await h.rtc(b, "renegotiate", { session: "https://example.org" }, 403);
  await h.rtc(a, "subscribe", { ...get, session: sa }, 403);
  assert.equal(h.calls.length, 3);
  await h.event(b.ws, "join", "lobby", { mute: false, deafen: false });
  const sb2 = await h.session(b);
  const sub = await h.rtc(b, "subscribe", { ...get, session: sb2 });
  assert.equal(sub.sdp, "offer");
  assert.equal(h.calls.at(-1).body.tracks[0].sessionId, sa);
  await h.rtc(b, "subscribe", { ...get, session: sb2 }, 409);
  await h.rtc(b, "renegotiate", { session: sb2, sdp: offer(sub.mid).replace("sendonly", "recvonly") });
  const snap = await h.request("rooms", null, b.access);
  assert.equal(snap.rooms[0].tracks[0].viewers, 1);
  assert.ok(!JSON.stringify(snap).includes(sa));
  await h.event(a.ws, "leave");
  assert.equal(h.calls.filter((c) => c.url.endsWith("/tracks/close")).length, 2);
  assert.equal(b.ws.events.at(-1).payload.rooms[0].tracks.length, 0);
  await h.rtc(a, "session", { room_id: "lobby" }, 403);
  await h.rtc(b, "close", { session: sb2 });
  await h.rtc(b, "close", { session: sb2 });
});

test("exclusive share, explicit subscription, separate screen audio and shutdown", async (t) => {
  const h = harness(t);
  const a = await h.join();
  const b = await h.join("Bob");
  const sa = await h.session(a);
  const sb = await h.session(b);
  await h.publish(a, sa, "screen_audio", "2", 409);
  const screen = await h.publish(a, sa, "screen", "1");
  await h.publish(b, sb, "screen", "1", 409);
  const audio = await h.publish(a, sa, "screen_audio", "2");
  await h.rtc(b, "subscribe", { session: sb, track_ids: [audio] }, 403);
  for (const id of [screen, audio]) {
    const res = await h.rtc(b, "subscribe", { session: sb, track_ids: [id] });
    await h.rtc(b, "renegotiate", {
      session: sb,
      sdp: offer(res.mid, id === screen ? "video" : "audio").replace("sendonly", "recvonly"),
    });
  }
  await h.rtc(b, "unsubscribe", { session: sb, track_ids: [screen] });
  const snap = await h.request("rooms", null, a.access);
  assert.deepEqual(
    snap.rooms[0].tracks.map((tr) => tr.viewers),
    [0, 0],
  );
  await h.rtc(a, "unsubscribe", { session: sa, track_ids: [screen] });
  assert.equal(b.ws.events.at(-1).payload.rooms[0].tracks.length, 0);
});

test("turn membership, replay prevention, RTC failures sanitized and failed closes retried", async (t) => {
  const h = harness(t);
  const a = await h.register();
  await h.rtc(a, "turn", {}, 403);
  const ws = await h.connect(a);
  await h.event(ws, "join", "work", { mute: false, deafen: false });
  const turn = await h.rtc(a, "turn", {});
  assert.equal(turn.iceServers.length, 1);
  const body = { request_id: "unique", room_id: "work" };
  const { session } = await h.rtc(a, "session", body);
  await h.rtc(a, "session", body, 409);
  assert.equal(h.calls.length, 2);
  await h.rtc(a, "publish", { session, kind: "mic", mid: "0", sdp: offer("0", "video") }, 400);
  await h.publish(a, session);
  h.fault(true);
  const failure = await h.rtc(
    a,
    "publish",
    { session, kind: "screen", mid: "1", sdp: offer("1", "video") },
    503,
  );
  assert.ok(!JSON.stringify([failure, h.logs]).includes("sensitive SDP"));
  await h.close(ws);
  const n = h.calls.length;
  h.fault(false);
  h.advance(30000);
  await h.alarm();
  assert.ok(h.calls.length > n);
});

test("conservative meter withdraws shares, rejects new VC and resets next UTC month", async (t) => {
  const h = harness(t, { WARN_GB: "0.001", LIMIT_GB: "0.005" });
  const a = await h.join();
  const b = await h.join("Bob");
  const sa = await h.session(a);
  const sb = await h.session(b);
  const screen = await h.publish(a, sa, "screen");
  const req = await h.rtc(b, "subscribe", { session: sb, track_ids: [screen] });
  await h.rtc(b, "renegotiate", {
    session: sb,
    sdp: offer(req.mid, "video").replace("sendonly", "recvonly"),
  });
  h.advance(30000);
  h.wake();
  await h.alarm();
  const snap = await h.request("rooms", null, b.access);
  assert.equal(snap.rooms[0].tracks.length, 0);
  await h.publish(a, sa, "screen", "3", 429);
  await h.rtc(b, "session", { room_id: "lobby" }, 429);
  const usage = await h.admin("usage");
  assert.ok(usage.bytes >= 5_000_000);
  h.advance(31 * 86400_000);
  await h.alarm();
  assert.equal((await h.admin("usage")).bytes, 0);
});

test("waiting screen consumes no SFU resources, viewer intent transfers to live track once", async (t) => {
  const h = harness(t);
  const a = await h.join("Alice"),
    b = await h.join("Bob"),
    c = await h.join("C", "work");
  const screen = await h.rtc(a, "announce", { room_id: "lobby" });
  assert.equal(b.ws.events.at(-1).payload.rooms[0].tracks[0].waiting, true);
  await h.rtc(b, "announce", { room_id: "lobby" }, 409);
  await h.rtc(c, "watch", { ...screen, watch: true }, 403);
  await h.rtc(b, "watch", { ...screen, watch: true });
  assert.equal(a.ws.events.at(-1).payload.rooms[0].tracks[0].viewers, 1);
  await h.rtc(b, "watch", { ...screen, watch: false });
  assert.equal(a.ws.events.at(-1).payload.rooms[0].tracks[0].viewers, 0);
  await h.rtc(b, "watch", { ...screen, watch: true });
  h.advance(31_000);
  await h.alarm();
  assert.equal(a.ws.events.at(-1).payload.rooms[0].tracks[0].viewers, 0);
  await h.rtc(a, "watch", { ...screen, watch: false });
  const next = await h.rtc(b, "announce", { room_id: "lobby" });
  await h.rtc(a, "watch", { ...next, watch: true });
  assert.equal(h.calls.length, 0);
  const sb = await h.session(b);
  const id = await h.publish(b, sb, "screen");
  const live = a.ws.events.at(-1).payload.rooms[0].tracks[0];
  assert.equal(live.waiting, false);
  assert.equal(live.viewers, 1);
  assert.notEqual(live.id, next.track_id);
  const session = await h.session(a);
  const res = await h.rtc(a, "subscribe", { session, track_ids: [id] });
  await h.rtc(a, "renegotiate", { session, sdp: offer(res.mid, "video").replace("sendonly", "recvonly") });
  assert.equal((await h.request("rooms", null, a.access)).rooms[0].tracks[0].viewers, 1);
  await h.rtc(a, "unsubscribe", { session, track_ids: [id] });
  assert.equal(a.ws.events.at(-1).payload.rooms[0].tracks[0].viewers, 0);
});

test("over-limit cannot be bypassed with irrelevant watch field", async (t) => {
  const h = harness(t, { WARN_GB: "0.001", LIMIT_GB: "0.005" });
  const a = await h.join();
  const session = await h.session(a);
  await h.publish(a, session, "screen");
  h.advance(12_000);
  await h.rtc(a, "session", { room_id: "lobby", watch: false }, 429);
});

test("already closed result completes pending cleanup", async (t) => {
  const h = harness(t);
  const a = await h.join();
  const session = await h.session(a);
  await h.publish(a, session);
  h.fault("closed");
  await h.rtc(a, "close", { session });
  assert.equal((await h.admin("usage")).unconfirmed_closes, 0);
});

test("unknown close failures return 503 without escaping the DO gate; alarm retries only outstanding mids", async (t) => {
  const h = harness(t);
  const a = await h.join();
  const session = await h.session(a);
  await h.publish(a, session);
  await h.publish(a, session, "screen", "1");
  h.fault("partial");
  const res = await h.rtc(a, "close", { session }, 503);
  assert.equal(res.error.code, "CLOSE_PENDING");
  assert.equal(h.resets(), 0);
  assert.equal((await h.admin("usage")).unconfirmed_closes, 1);
  h.fault(false);
  h.advance(30_000);
  await h.alarm();
  assert.deepEqual(h.calls.at(-1).body.tracks, [{ mid: "1" }]);
  assert.equal((await h.admin("usage")).unconfirmed_closes, 0);
});

test("turn credentials consume a server-side budget and cannot be farmed by reconnecting", async (t) => {
  const h = harness(t);
  const a = await h.join();
  for (let i = 0; i < 4; i++) await h.rtc(a, "turn", {});
  const ws = await h.connect(a);
  await h.event(ws, "join", "lobby", { mute: true, deafen: false });
  await h.rtc(a, "turn", {}, 429);
  assert.equal(h.calls.length, 4);
  assert.ok((await h.admin("usage")).bytes > 0);
  assert.ok(!JSON.stringify([...h.db]).includes("credential"));
});

test("low remaining budget or incorrect room rejects TURN before upstream contact", async (t) => {
  const h = harness(t, { WARN_GB: "0.001", LIMIT_GB: "0.005" });
  const a = await h.join();
  await h.rtc(a, "turn", { room_id: "game" }, 403);
  await h.rtc(a, "turn", {}, 429);
  assert.equal(h.calls.length, 0);
});

test("deferred screen and mic cannot be discovered or pulled until the publisher confirms ready", async (t) => {
  const h = harness(t);
  const a = await h.join("Alice"),
    b = await h.join("Bob");
  const session = await h.session(a),
    other = await h.session(b);
  const placeholder = await h.rtc(a, "announce", { room_id: "lobby" });
  await h.rtc(b, "watch", { ...placeholder, watch: true });
  const tracks = async () => (await h.request("rooms", null, b.access)).rooms[0].tracks;
  for (const [mid, kind] of [
    ["0", "mic"],
    ["1", "screen"],
  ]) {
    const { track_id } = await h.rtc(a, "publish", {
      session,
      kind,
      mid,
      sdp: offer(mid, kind === "screen" ? "video" : "audio"),
      defer: true,
    });
    const hidden = await tracks();
    assert.ok(!hidden.some((t) => t.id === track_id));
    assert.equal(hidden.find((t) => t.id === placeholder.track_id).viewers, 1);
    await h.rtc(b, "subscribe", { session: other, track_ids: [track_id] }, 403);
    await h.rtc(b, "ready", { session: other, track_id }, 403);
    await h.rtc(a, "ready", { session, track_id });
    const live = (await tracks()).find((t) => t.id === track_id);
    assert.ok(live && !live.waiting);
    if (kind === "screen") assert.equal(live.viewers, 1);
  }
  assert.equal((await tracks()).length, 2);
});

test("closing a deferred screen before /ready clears the abandoned reservation", async (t) => {
  const h = harness(t);
  const a = await h.join(),
    b = await h.join("Bob");
  const session = await h.session(a);
  const placeholder = await h.rtc(a, "announce", { room_id: "lobby" });
  await h.rtc(b, "watch", { ...placeholder, watch: true });
  await h.rtc(a, "publish", { session, kind: "screen", mid: "v", sdp: offer("v", "video"), defer: true });
  await h.rtc(a, "close", { session });
  assert.equal((await h.request("rooms", null, b.access)).rooms[0].tracks.length, 0);
});
test("twenty share cycles clean both sides, retaining the mic and leaving no pending closes", async (t) => {
  const h = harness(t);
  const a = await h.join(),
    b = await h.join("Bob");
  const sender = await h.session(a),
    receiver = await h.session(b);
  await h.publish(a, sender);
  for (let i = 0; i < 20; i++) {
    const placeholder = await h.rtc(a, "announce", { room_id: "lobby" });
    await h.rtc(b, "watch", { ...placeholder, watch: true });
    const session = await h.session(a);
    for (const kind of ["screen", "screen_audio"]) {
      const video = kind === "screen";
      const mid = video ? "v" : "a",
        raw = offer(mid, video ? "video" : "audio");
      const { track_id } = await h.rtc(a, "publish", { session, kind, mid, sdp: raw, defer: true });
      await h.rtc(a, "ready", { session, track_id });
      const res = await h.rtc(b, "subscribe", { session: receiver, track_ids: [track_id] });
      const sdp = offer(res.mid, video ? "video" : "audio").replace("sendonly", "recvonly");
      await h.rtc(b, "renegotiate", { session: receiver, sdp });
    }
    await h.rtc(a, "close", { session });
    const tracks = (await h.request("rooms", null, b.access)).rooms[0].tracks;
    assert.deepEqual(
      tracks.map((t) => t.kind),
      ["mic"],
    );
    if (i === 9) {
      h.advance(60_000);
      await h.event(a.ws, "ping");
      await h.event(b.ws, "ping");
      h.wake();
    }
  }
  assert.equal((await h.admin("usage")).unconfirmed_closes, 0);
});

test("presence fan-out shares a consistent revision, and idle pings do not broadcast", async (t) => {
  const h = harness(t);
  const users = [await h.join(), await h.join("Bob"), await h.join("Chie", "work")];
  const before = users.map(({ws}) => ws.events.length);
  const changed = await h.event(users[0].ws, "mute_changed", "lobby", { mute: true }, "fanout");
  const batches = users.map(({ws}, i) => ws.events.slice(before[i]));
  assert.deepEqual(batches[0].map(e => e.type), ["member_updated", "snapshot"]);
  for (const batch of batches) {
    assert.deepEqual(batch, batches[0]);
    for (const e of batch) assert.equal(e.revision, changed.revision);
    assert.equal(batch[1].payload.revision, changed.revision);
  }
  const after = users.map(({ws}) => ws.events.length);
  await h.event(users[0].ws, "ping", "lobby", {}, "heartbeat");
  assert.equal(users[0].ws.events.at(-1).type, "pong");
  assert.deepEqual(users.map(({ws}, i) => ws.events.length - after[i]), [1, 0, 0]);
});
