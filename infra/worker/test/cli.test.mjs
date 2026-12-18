import assert from "node:assert/strict";
import { test } from "node:test";
import { adminCall } from "../admin.mjs";

test("CLI restricts credentials to configured TLS origin and never follows redirects", async (t) => {
  const secret = "c".repeat(64);
  const env = { PICO_ORIGIN: "https://testing.invalid", ADMIN_TOKEN: secret };
  t.mock.method(globalThis, "fetch", async (url, options) => {
    assert.equal(url, env.PICO_ORIGIN + "/v1/admin/invites/revoke");
    assert.equal(options.redirect, "error");
    assert.equal(options.headers.Authorization, "Bearer " + secret);
    assert.equal(JSON.parse(options.body).invite, "a".repeat(64));
    return Response.json({ ok: true });
  });
  for (const origin of [
    "http://testing.invalid",
    "https://name:pw@testing.invalid",
    "https://testing.invalid/path",
    "https://testing.invalid?x=y",
    "https://testing.invalid#frag",
  ]) {
    await assert.rejects(adminCall({ ...env, PICO_ORIGIN: origin }, "issue"));
  }
  await assert.rejects(adminCall(env, "revoke-invite"));
  assert.deepEqual(await adminCall({ ...env, PICO_INVITE: "a".repeat(64) }, "revoke-invite"), { ok: true });
  assert.equal(fetch.mock.calls.length, 1);
});
