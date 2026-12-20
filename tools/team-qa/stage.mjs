import { mkdirSync, copyFileSync, existsSync, cpSync, readFileSync, readdirSync } from "node:fs";
import { dirname, resolve, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";
import assert from "node:assert/strict";
const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(process.argv[2] || ".bundle");
const web = resolve(process.env.QA_WEB || "../../releases/mobile-figma");
const testers = resolve(process.env.MAT_ROOT);
const script = readFileSync(join(here, "audit.py"), "utf8");
const copy = (src, path) => {
  const dest = join(root, path);
  mkdirSync(dirname(dest), { recursive: true });
  copyFileSync(src, dest);
};
assert(existsSync(join(web, "index.html")), "Export the fixture web app first.");
assert(!existsSync(root), "Choose an empty, new output folder.");
const jsdir = join(web, "_expo/static/js/web");
const entry = readdirSync(jsdir).filter((name) => name.startsWith("entry-") && name.endsWith(".js"));
assert(entry.length === 1, "Use a clean export.");
const bundle = readFileSync(join(jsdir, entry[0]), "utf8");
assert(
  bundle.includes("http://127.0.0.1:8080") &&
    !bundle.includes(".sslip.io") &&
    !bundle.includes("simulator-only"),
  "Use the loopback test export.",
);
for (const path of ["scripts/dashboard.py", "scripts/ecr_trace.py", "LICENSE"]) {
  const src = join(testers, path);
  const hash = createHash("sha256").update(readFileSync(src)).digest("hex");
  assert(script.includes('"' + path + '": "' + hash + '"'), "Check mobile-agent-testers revision.");
  copy(src, "testers/" + path);
}
copy(join(here, "Dockerfile"), "Dockerfile");
for (const f of [
  "figma/benefit.png",
  "figma/student-enrolled.png",
  "figma/welcome.png",
  "categories/policy.png",
]) {
  const asset = "apps/mobile/assets/" + f;
  copy(join(here, "../..", asset), "tools/team-qa/art/" + f);
}
copy(join(here, "../design/fixtures.mjs"), "tools/design/fixtures.mjs");
for (const f of [
  "package.json",
  "package-lock.json",
  "access.mjs",
  "server.mjs",
  "design-sync.mjs",
  "funnel/provision.mjs",
  "check.mjs",
  "health.mjs",
  "queue.mjs",
  "catalog.mjs",
  "runner.mjs",
  "lookup.mjs",
  "scenarios.mjs",
  "fixture.mjs",
  "audit.py",
  "public/index.html",
  "public/entry.html",
  "public/entry.js",
  "public/app.js",
  "public/map.mjs",
  "public/flow.mjs",
  "public/map.css",
  "public/style.css",
  "public/mazimi.png",
]) {
  copy(join(here, f), "tools/team-qa/" + f);
}
cpSync(web, join(root, "web"), {
  recursive: true,
  filter: (src) => !/(^|\/)\.[^/]+|\.(?:map|env|key|p8|p12|pem)$/i.test(src),
});
console.log("Staged mobile web app and checker.");
