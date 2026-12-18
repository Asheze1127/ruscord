// Creates only local, throwaway credentials and a trust anchor. Never deploys.
import { spawn, spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { request } from "node:https";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

if (process.platform === "win32") throw new Error("Run this POSIX test in Linux or macOS.");
const workerSource = fileURLToPath(new URL("../", import.meta.url));
const root = fileURLToPath(new URL("../../../", import.meta.url));
const sandbox = mkdtempSync(join(tmpdir(), "pico-local-e2e-"));
const inSandbox = (name) => join(sandbox, name);
const host = "127.0.0.1";
const nonce = () => randomBytes(32).toString("hex");
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const env = { ...process.env };
for (const key of Object.keys(env))
  if (/^(CLOUDFLARE_|CF_|PICO_E2E_|NODE_TLS_REJECT_UNAUTHORIZED$)/i.test(key)) delete env[key];
env.NO_PROXY = [env.NO_PROXY, host, "localhost"].filter(Boolean).join(",");
env.no_proxy = env.NO_PROXY;
env.WRANGLER_SEND_METRICS = "false";
env.XDG_CONFIG_HOME = inSandbox("config");
env.CI = "1";

function openssl(...args) {
  const r = spawnSync("openssl", args, { cwd: sandbox, env, encoding: "utf8", stdio: "pipe" });
  if (r.error || r.status !== 0) throw new Error(`openssl failed: ${r.error ?? r.stderr}`);
}

async function freePort() {
  const socket = createServer();
  socket.listen(0, host);
  await once(socket, "listening");
  const { port } = socket.address();
  await new Promise((resolve) => socket.close(resolve));
  return port;
}

function call(port, ca, path, body, token) {
  return new Promise((resolve, reject) => {
    const payload = body === undefined ? undefined : JSON.stringify(body);
    const headers = token ? { Authorization: `Bearer ${token}` } : {};
    if (payload) {
      headers["Content-Type"] = "application/json";
      headers["Content-Length"] = Buffer.byteLength(payload);
    }
    const req = request({
      host, port, path, ca, headers, agent: false,
      rejectUnauthorized: true, method: payload ? "POST" : "GET",
    }, (res) => {
      const chunks = [];
      res.on("data", (chunk) => chunks.push(chunk));
      res.on("error", reject);
      res.on("end", () => resolve({ code: res.statusCode, text: Buffer.concat(chunks).toString() }));
    });
    req.on("error", reject);
    req.setTimeout(1000, () => req.destroy(new Error("HTTPS request timeout")));
    req.end(payload);
  });
}

let worker;
let rust;
function stop(child, signal) {
  if (!child?.pid) return;
  try { process.kill(-child.pid, signal); } catch (err) { if (err.code !== "ESRCH") throw err; }
}
for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143]]) {
  process.once(signal, () => {
    stop(worker, "SIGKILL");
    stop(rust, "SIGKILL");
    rmSync(sandbox, { recursive: true, force: true });
    process.exit(code);
  });
}

try {
  cpSync(join(workerSource, "src"), inSandbox("src"), { recursive: true });
  cpSync(join(workerSource, "wrangler.toml"), inSandbox("wrangler.toml"));
  cpSync(join(workerSource, "tsconfig.json"), inSandbox("tsconfig.json"));
  const admin = nonce();
  writeFileSync(inSandbox(".dev.vars"), `ADMIN_TOKEN=${admin}\n`, { mode: 0o600 });
  openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj",
    "/CN=Pico Local E2E CA", "-addext", "basicConstraints=critical,CA:TRUE",
    "-addext", "keyUsage=critical,keyCertSign,cRLSign", "-keyout", "ca.key", "-out", "ca.pem");
  openssl("req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=Pico Local E2E",
    "-keyout", "leaf.key", "-out", "leaf.csr");
  writeFileSync(inSandbox("leaf.ext"), `basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:${host}\n`);
  openssl("x509", "-req", "-in", "leaf.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
    "-CAcreateserial", "-days", "1", "-extfile", "leaf.ext", "-out", "leaf.pem");

  const ca = readFileSync(inSandbox("ca.pem"));
  const port = await freePort();
  worker = spawn("npx", [
    "--yes", "wrangler@4.173.1", "dev", "--local", "--local-protocol", "https", "--ip", host,
    "--port", String(port), "--https-key-path", "leaf.key", "--https-cert-path", "leaf.pem",
    "--persist-to", inSandbox("state"), "--show-interactive-dev-session=false",
  ], { cwd: sandbox, env, stdio: "inherit", detached: true });
  let startupError;
  worker.on("error", (error) => { startupError = error; });
  worker.on("exit", (code, signal) => { startupError = new Error(`Wrangler exited: ${code ?? signal}`); });
  const deadline = Date.now() + 120_000;
  let ready = false;
  while (!ready && Date.now() < deadline) {
    if (startupError) throw startupError;
    const result = await call(port, ca, "/v1/rooms").catch(() => null);
    ready = result?.code === 401;
    if (!ready) await delay(250);
  }
  if (!ready) throw new Error("Trusted local Worker did not start within 120 seconds.");

  async function issueInvite() {
    const reply = await call(port, ca, "/v1/admin/invites", { request_id: nonce() }, admin);
    if (reply.code !== 200) throw new Error(`Local invite creation failed: HTTP ${reply.code}`);
    const invite = JSON.parse(reply.text).invite;
    if (!/^[a-f0-9]{64}$/.test(invite)) throw new Error("Invalid local invite response");
    return invite;
  }
  rust = spawn("cargo", ["test", "--locked", "-p", "pico-core", "net::local_worker_test::real_worker_tls_e2e", "--",
    "--exact", "--ignored", "--nocapture"], {
    cwd: root, detached: true, stdio: "inherit", env: {
      ...env, PICO_E2E_PORT: String(port), PICO_E2E_CA: inSandbox("ca.pem"),
      PICO_E2E_INVITE_A: await issueInvite(), PICO_E2E_INVITE_B: await issueInvite(),
    },
  });
  const [code, signal] = await once(rust, "exit");
  if (code !== 0) throw new Error(`Native HTTP/WS test exited with ${code ?? signal}`);
} finally {
  const stopped = worker?.pid && worker.exitCode === null && worker.signalCode === null
    ? once(worker, "exit") : Promise.resolve();
  stop(worker, "SIGTERM");
  await Promise.race([stopped, delay(1500)]);
  stop(worker, "SIGKILL");
  rmSync(sandbox, { recursive: true, force: true });
}
