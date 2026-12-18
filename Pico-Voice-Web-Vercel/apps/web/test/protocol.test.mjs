import assert from "node:assert/strict";
import { test } from "node:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, cpSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { originOf, wsTarget, rtcEvent, requestPayload, remoteMics, iceConfig } from "../src/protocol.js";

test("build accepts only a fixed HTTPS worker origin without credentials or a path", () => {
  assert.equal(originOf("https://pico.example.com/"), "https://pico.example.com");
  for (const unsafe of [undefined, "http://pico.example.com", "https://a@pico.example.com",
    "https://pico.example.com/a", "https://pico.example.com/?secret=1", "https://pico.example.com/#x"])
    assert.throws(() => originOf(unsafe));
});

test("device token stays out of the URL, signaling conforms to the Worker", () => {
  const token = "a".repeat(64);
  const [url, protocols] = wsTarget("https://pico.example.com", token);
  assert.equal(url, "wss://pico.example.com/v1/ws");
  assert.deepEqual(protocols, ["pico.v1", "auth." + token]);
  assert.throws(() => wsTarget("https://pico.example.com", token + ",foo"));
  assert.deepEqual(rtcEvent("join","game",{ mute: false },"id"), {
    v: 1, type: "join", room_id: "game", payload: { mute:false }, request_id:"id"
  });
  assert.equal(JSON.parse(requestPayload({ request_id:"unused" }, "id")).request_id, "id");
});

test("receive only a different device's ready microphones in the current room", () => {
  const track = (id, owner_device_id, kind, waiting = false) => ({ id, owner_device_id, kind, waiting });
  const snapshot = { rooms: [
    {room_id: "lobby", tracks: [track("own", "A","mic"),track("other", "B","mic"),track("vid","B","screen"),track("pending","C","mic",true)]},
    {room_id: "work", tracks: [track("wrong", "D","mic")]}
  ] };
  assert.deepEqual(remoteMics(snapshot, "lobby", "A").map((x) => x.id), ["other"]);
  assert.deepEqual(remoteMics(null, "lobby", "A"), []);
});

test("ICE drops legacy port 53 without losing TURN authentication", () => {
  const server = { urls: ["turn:host:53?transport=udp", "turns:host:443?transport=tcp"], username:"one", credential:"two" };
  assert.deepEqual(iceConfig([server]).iceServers, [{ ...server, urls: [server.urls[1]] }]);
  assert.throws(() => iceConfig([{urls:["turn:host:53"]}]));
});

test("static build embeds only the public origin and does not emit other env variables", () => {
  const tmp = mkdtempSync(join(tmpdir(), "pico-build-"));
  try {
    const root = fileURLToPath(new URL("../", import.meta.url));
    for (const name of ["src","build.mjs","package.json"]) cpSync(join(root,name),join(tmp,name), { recursive:true });
    const built = spawnSync(process.execPath, ["build.mjs"], {cwd:tmp, env:{ ...process.env,
      PICO_WORKER_ORIGIN:"https://worker.example.com", ADMIN_TOKEN:"do-not-bundle" }});
    assert.equal(built.status, 0, built.stderr.toString());
    const config = readFileSync(join(tmp,"dist","config.js"),"utf8");
    const html = readFileSync(join(tmp,"dist","index.html"),"utf8");
    assert.match(config,/https:\/\/worker\.example\.com/);
    assert.match(html,/connect-src[^;]+wss:\/\/worker\.example\.com/);
    assert.ok(!(config+html).includes("do-not-bundle"));
  } finally { rmSync(tmp,{ recursive:true, force:true }); }
});
