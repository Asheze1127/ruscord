import assert from "node:assert/strict";
import { test } from "node:test";
import { harness } from "./harness.mjs";

test("browser origin is explicit, CORS is narrow, and WS uses normal device auth", async (t) => {
  const Origin = "https://mobile.example.test";
  const h = harness(t, { WEB_ORIGIN: Origin });
  const url = (name) => "https://testing.invalid/v1/" + name;
  const edge = (path, options) => h.edge(new Request(url(path), options));
  const preflight = (path, origin, method) => edge(path, {
    method: "OPTIONS", headers: { Origin: origin, "Access-Control-Request-Method": method }
  });

  const cors = await preflight("invites/redeem", Origin, "POST");
  assert.equal(cors.status, 204);
  assert.equal(cors.headers.get("access-control-allow-origin"), Origin);
  assert.equal(cors.headers.get("access-control-allow-credentials"), null);
  assert.equal((await preflight("auth/refresh", Origin, "GET")).status, 400);
  for (const origin of ["null", "https://other.example.test", Origin + ".elsewhere.test"]) {
    const denied = await preflight("auth/refresh", origin, "POST");
    assert.equal(denied.status, 403);
    assert.equal(denied.headers.get("access-control-allow-origin"), null);
  }
  assert.equal((await preflight("admin/invites", Origin, "POST")).status, 403);
  assert.equal((await edge("rooms?access=anything", { headers: { Origin } })).status, 403);
  const rejected = await edge("rooms", { headers: { Origin } });
  assert.equal(rejected.status, 401);
  assert.equal(rejected.headers.get("access-control-allow-origin"), Origin);
  const user = await h.request("invites/redeem", { invite: await h.invite(), display_name: "Web" }, null, 200, { Origin });
  const ws = (protocol) => edge("ws", { headers: { Origin, Upgrade: "websocket", "Sec-WebSocket-Protocol": protocol } });
  assert.equal((await ws("pico.v1")).status, 401);
  assert.equal((await ws("pico.v1, auth." + "a".repeat(64))).status, 401);
  const upgraded = await ws("pico.v1, auth." + user.access);
  assert.equal(upgraded.status, 101);
  assert.equal(upgraded.headers.get("sec-websocket-protocol"), "pico.v1");
  assert.equal(upgraded.headers.get("access-control-allow-origin"), null);
  assert.ok(await h.connect(await h.register("Native")));
});

test("web access is opt-in; native traffic still works without a web origin", async (t) => {
  const h = harness(t);
  const user = await h.register();
  const res = await h.edge(new Request("https://testing.invalid/v1/rooms", {
    headers: { Origin: "https://mobile.example.test", Authorization: "Bearer " + user.access },
  }));
  assert.equal(res.status, 403);
  assert.equal((await h.request("rooms", null, user.access)).rooms.length, 3);
});
