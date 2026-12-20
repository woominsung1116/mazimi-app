// Member screens move to the app web (src/proxy.ts, src/lib/appWeb.ts): a
// local Next build started with APP_DOMAIN set, read without following
// redirects. Never calls a production host. Run npm run build first.
import assert from "node:assert/strict";
import net from "node:net";
import { get as getHttp } from "node:http";
import path from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const web = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const APP = "app.example.test";
const TEAM = "https://mazimi-qa.tail874359.ts.net";
const freePort = net.createServer();
await new Promise(resolve => freePort.listen(0, "127.0.0.1", resolve));
const port = freePort.address().port;
await new Promise(resolve => freePort.close(resolve));
// API_INTERNAL_URL points nowhere: the kept /bff and /auth routes answer with their own errors.
const server = spawn(process.execPath, [path.join(web, "node_modules/next/dist/bin/next"), "start", "--hostname", "127.0.0.1", "--port", String(port)], {
  cwd: web, stdio: "ignore", env: { ...process.env, APP_DOMAIN: APP, MAZIMI_TEAM_SITE: TEAM, API_INTERNAL_URL: "http://127.0.0.1:9" },
});
const base = `http://127.0.0.1:${port}`;
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
const get = url => fetch(`${base}${url}`, { redirect: "manual" });

// Member screen → app web screen, query dropped.
const moved = [
  ["/", "/"],
  ["/login", "/login"],
  ["/login?callbackUrl=%2Fdashboard", "/login"],
  ["/onboarding", "/onboarding"],
  ["/onboarding/step2", "/onboarding"],
  ["/dashboard", "/"],
  ["/preview", "/"],
  ["/programs", "/explore"],
  ["/programs?category=housing", "/explore"],
  ["/programs/0b8f6c1e-6a8e-4c1f-9d55-3d0b2f6f9a10", "/programs/0b8f6c1e-6a8e-4c1f-9d55-3d0b2f6f9a10"],
  ["/alerts", "/notifications"],
  ["/my/saved", "/manage"],
  ["/my/applications", "/applications"],
  ["/settings", "/profile"],
  ["/no-such-page", "/"],
  ["/administrator", "/"],
];
// Kept here: the admin and its sign-in, session routes, the BFF, the crawler policy, public files.
const kept = [
  "/admin",
  "/admin/programs",
  "/login?callbackUrl=%2Fadmin%2Fprograms",
  "/login?error=expired&callbackUrl=%2Fadmin",
  "/auth/login/kakao?callbackUrl=%2Fadmin",
  "/auth/callback?error=cancelled",
  "/bff/api/v1/auth/me",
  "/crawler-policy",
  "/manifest.json",
  "/sw.js",
  "/sw-register.js",
];

const failures = [];
try {
  let ready = false;
  for (let attempt = 0; attempt < 100 && !ready; attempt++) {
    if (server.exitCode !== null) throw new Error("Local Next server exited before startup");
    ready = await get("/crawler-policy").then(r => r.ok, () => false);
    if (!ready) await delay(100);
  }
  assert(ready, "Local Next server should start");
  for (const path of ["/login", "/login?callbackUrl=%2Fdashboard", "/login?callbackUrl=%2Fadmin%2Ftests"]) {
    const code = await new Promise((resolve, reject) => {
      getHttp(base + path, { headers: { host: new URL(TEAM).host } }, response => {
        response.resume();
        resolve(response.statusCode);
      }).on("error", reject);
    });
    assert.equal(code, 200, "Team login should always stay on the team site");
  }
  for (const [from, to] of moved) {
    const response = await get(from);
    const location = response.headers.get("location");
    if (response.status !== 301 || location !== `https://${APP}${to}`) failures.push(`${from}: ${response.status} ${location} (want 301 https://${APP}${to})`);
  }
  for (const url of kept) {
    const response = await get(url);
    const location = response.headers.get("location") ?? "";
    if (location.includes(APP)) failures.push(`${url}: moved to ${location}`);
  }
  for (const url of ["/admin", "/crawler-policy", "/login?callbackUrl=%2Fadmin", "/sw.js"]) {
    const response = await get(url);
    if (response.status !== 200) failures.push(`${url}: ${response.status} (want 200)`);
  }
} finally {
  server.kill();
}
assert.deepEqual(failures, [], failures.join("\n"));
console.log(`app web redirects: ${moved.length} moved, ${kept.length} kept`);
