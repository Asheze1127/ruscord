import { mkdir, cp, writeFile, readFile } from "node:fs/promises";
import { originOf } from "./src/protocol.js";

const origin = originOf(process.env.PICO_WORKER_ORIGIN);
const from = new URL("./src/", import.meta.url);
const dist = new URL("./dist/", import.meta.url);
const html = (await readFile(new URL("index.html", from), "utf8")).replace("__PICO_CONNECT__", origin + " " + origin.replace(/^https:/, "wss:"));
await mkdir(dist, { recursive: true });
for (const name of ["client.js", "protocol.js", "style.css", "mark.svg"])
  await cp(new URL(name, from), new URL(name, dist));
await writeFile(new URL("index.html", dist), html);
await writeFile(new URL("config.js", dist), "export const ORIGIN = " + JSON.stringify(origin) + ";\n");
console.log("Built Pico Voice Web into dist/");
