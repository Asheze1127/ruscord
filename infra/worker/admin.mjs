import { pathToFileURL } from "node:url";

export async function adminCall(env, cmd) {
  const origin = new URL(env.PICO_ORIGIN);
  const admin = env.ADMIN_TOKEN;
  if (
    origin.protocol !== "https:" ||
    origin.origin !== env.PICO_ORIGIN ||
    !/^[0-9a-f]{64}$/.test(admin ?? "")
  )
    throw new Error("Invalid origin or admin credential");
  const operations = new Map([
    ["issue", ["invites", {}]],
    ["usage", ["usage", {}]],
    ["revoke-invite", ["invites/revoke", { invite: env.PICO_INVITE }]],
    ["revoke-device", ["devices/revoke", { device_id: env.PICO_DEVICE }]],
  ]);
  const entry = operations.get(cmd);
  if (!entry) throw new Error("Unknown action");
  if (cmd === "revoke-invite" && !/^[a-f0-9]{64}$/.test(env.PICO_INVITE ?? ""))
    throw new Error("Invalid invite");
  if (cmd === "revoke-device" && !/^[0-9a-f-]{36}$/.test(env.PICO_DEVICE ?? ""))
    throw new Error("Invalid device");
  const [path, body] = entry;
  const res = await fetch(origin.origin + "/v1/admin/" + path, {
    method: "POST",
    redirect: "error",
    signal: AbortSignal.timeout(10_000),
    headers: { Authorization: "Bearer " + admin, "Content-Type": "application/json" },
    body: JSON.stringify({ ...body, request_id: crypto.randomUUID() }),
  });
  if (!res.ok) throw new Error("Operation failed");
  return res.json();
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const result = await adminCall(process.env, process.argv[2]);
    // 'issue' is the only command that deliberately emits a one-use secret.
    if (process.argv[2] === "issue") console.log(result.invite);
    else if (process.argv[2] === "usage") console.log(JSON.stringify(result));
    else console.log("OK");
  } catch {
    console.error("管理操作に失敗しました。接続先、認証、操作名と対象を確認してください。");
    process.exitCode = 1;
  }
}
