// Run inside an isolated, offline QA image with only the key volumes.
// A re-run preserves the admin key and refreshes only the scoped invitation.
import { existsSync, readFileSync, renameSync, writeFileSync, chmodSync } from "node:fs";
import { accessFor, randomSecret } from "../access.mjs";

const site = "https://mazimi-qa.tail874359.ts.net";
const key = readFileSync("/run/keys/entry", "utf8").trim();
const code = accessFor(key, site).link.split("#")[1];
const path = "/out/board/bridge";
const bridge = existsSync(path) ? readFileSync(path, "utf8").trim() : randomSecret();
if (!/^[a-zA-Z0-9_-]{43}$/.test(bridge) || bridge === code) throw Error("Invalid bridge key");
function install(file, value) {
  writeFileSync(file + ".tmp", value, { mode: 0o400 });
  chmodSync(file + ".tmp", 0o444);
  renameSync(file + ".tmp", file);
}
if (!existsSync(path)) install(path, bridge);
install("/out/web/web.json", JSON.stringify({ bridge, code }));
console.log("Team site credentials prepared.");
