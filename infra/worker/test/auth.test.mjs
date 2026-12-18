import assert from "node:assert/strict";
import { test } from "node:test";
import { harness } from "./harness.mjs";

test("single-use random invitation is atomically consumed and never stored raw", async (t) => {
  const { request, invite, db } = harness(t);
  await request("admin/invites", {}, undefined, 401);
  await request("rooms", null, undefined, 401);
  const code = await invite();
  assert.match(code, /^[0-9a-f]{64}$/);
  const body = { invite: code, display_name: "ボイス" };
  const [user] = await Promise.all([
    request("invites/redeem", body),
    request("invites/redeem", body, null, 403),
  ]);
  const stored = JSON.stringify([...db]);
  for (const secret of [code, user.access, user.refresh]) assert.ok(!stored.includes(secret));
  const rooms = await request("rooms", null, user.access);
  assert.deepEqual(
    rooms.rooms.map((r) => r.name),
    ["雑談", "ゲーム", "作業"],
  );
});

test("invite expiration and revoke fail closed, name validation before consumption", async (t) => {
  const h = harness(t);
  const invite = await h.invite();
  for (const display_name of ["", "  ", "\u0000A", "a".repeat(33)])
    await h.request("invites/redeem", { invite, display_name }, null, 400);
  await h.admin("invites/revoke", { invite });
  await h.request("invites/redeem", { invite, display_name: "Test" }, null, 403);
  const old = await h.invite();
  h.advance(86400_000);
  await h.request("invites/redeem", { invite: old, display_name: "Test" }, null, 403);
});

test("refresh rotates both tokens without losing WS, old secrets and revoked device rejected", async (t) => {
  const h = harness(t);
  const user = await h.join("Alice");
  const next = await h.request("auth/refresh", { refresh: user.refresh });
  assert.notEqual(next.refresh, user.refresh);
  assert.notEqual(next.access, user.access);
  assert.equal(next.device_id, user.device_id);
  await h.request("auth/refresh", { refresh: user.refresh }, null, 401);
  await h.request("rooms", null, user.access, 401);
  assert.equal((await h.event(user.ws, "ping")).type, "pong");
  await h.request("rooms", null, next.access);
  await h.admin("devices/revoke", { device_id: user.device_id });
  assert.ok(user.ws.closed);
  await h.request("rooms", null, next.access, 401);
  await h.request("auth/refresh", { refresh: next.refresh }, null, 401);
});

test("expired access and refresh fail; heartbeat expiration and hibernation recover safely", async (t) => {
  const h = harness(t);
  const user = await h.join();
  h.wake();
  h.advance(89_000);
  await h.alarm();
  assert.ok(!user.ws.closed);
  h.advance(1000);
  await h.alarm();
  assert.ok(user.ws.closed);
  assert.equal((await h.request("rooms", null, user.access)).rooms[0].members.length, 0);
  h.advance(900_000);
  await h.request("rooms", null, user.access, 401);
  h.advance(30 * 86400_000);
  await h.request("auth/refresh", { refresh: user.refresh }, null, 401);
});

test("input size, malformed WS, auth and rate limits", async (t) => {
  const h = harness(t);
  await h.request("auth/refresh", { refresh: "a".repeat(66000) }, null, 400);
  const user = await h.join();
  for (const msg of ["{", "null", "[]", "{}", new ArrayBuffer(12), "x".repeat(4097)]) {
    await h.raw(user.ws, msg);
    assert.equal(user.ws.events.at(-1).type, "error");
  }
  for (let i = 0; i < 40; i++)
    await h.request("rooms", null, "bad", i >= 30 ? 429 : 401, { "CF-Connecting-IP": "192.0.2.2" });
  assert.ok(h.logs.length > 0);
});

test("invalid requests throttle before processing even a valid single-use invite", async (t) => {
  const h = harness(t);
  const invite = await h.invite();
  for (let i = 0; i < 30; i++) await h.request("auth/refresh", { refresh: "a".repeat(66000) }, null, 400);
  const data = { invite, display_name: "Bob" };
  await h.request("invites/redeem", data, null, 429);
  h.advance(60_001);
  await h.request("invites/redeem", data);
});
