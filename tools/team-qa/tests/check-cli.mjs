// Start two isolated local helpers and a mock board. No model calls,
// production sessions, third-party sign-in pages or GitHub requests.
import { chromium } from "playwright";
import { strict as assert } from "node:assert";
import { createServer } from "node:net";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createEditor } from "../editor/service.mjs";

const team = "http://127.0.0.1:8790";
const browser = await chromium.launch();
const devices = [];
const errors = [];
const launches = [];
const view = async (width, embedded, setup) => {
  const holder = createServer();
  holder.listen(0, "127.0.0.1");
  await once(holder, "listening");
  const { port } = holder.address();
  await new Promise(done => holder.close(done));
  const editor = createEditor({
    port,
    client: { origin: team },
    probe: async name => setup[name],
    capture: async () => { throw new Error("no selection"); },
    inspect: async () => null,
    login: async name => {
      launches.push([width, name]);
      setup[name] = "connected";
    },
  });
  devices.push(editor);
  editor.server.listen(port, "127.0.0.1");
  await once(editor.server, "listening");
  const context = await browser.newContext({ viewport: { width, height: 760 } });
  // Model the browser's local-network prompt for this test site only.
  await context.grantPermissions(["local-network-access"], { origin: team });
  let offline = false;
  await context.route("**/*", async route => {
    const url = new URL(route.request().url());
    if (url.origin === "http://127.0.0.1:8791" || url.origin === "http://127.0.0.1:8792")
      return route.abort();
    if (url.origin === editor.origin)
      return offline ? route.abort() : route.continue();
    if (url.origin !== team) {
      errors.push("unexpected external request");
      return route.abort();
    }
    const file = url.pathname.replace(/^\/bff\/team\//, "/");
    if (file === "/api/state") {
      if (url.search) await new Promise(done => setTimeout(done, 250));
      return route.fulfill({ json: { runs: [], current: null, cursor: "fixture" } });
    }
    const name = file === "/" || file === "/board" ? "index.html" : file.slice(1);
    if (!["index.html", "catalog.mjs", "map.mjs", "flow.mjs", "app.js", "map.css", "style.css", "mazimi.png"].includes(name))
      return route.fulfill({ status: 404 });
    const path = name === "catalog.mjs" ? "../catalog.mjs" : "../public/" + name;
    const kind = name.split(".").at(-1);
    const type = { js: "text/javascript", mjs: "text/javascript", css: "text/css", html: "text/html", png: "image/png" }[kind];
    let body = await readFile(new URL(path, import.meta.url));
    if (name === "app.js") body = body.toString().replaceAll(embedded ? "http://127.0.0.1:8791" : "http://127.0.0.1:8792", editor.origin);
    return route.fulfill({ body, contentType: type });
  });
  const p = await context.newPage();
  p.setDefaultTimeout(6000);
  p.on("pageerror", e => errors.push(e.name + ": " + e.message.slice(0, 90)));
  await p.goto(team + (embedded ? "/bff/team/board" : "/"));
  await p.locator("#options > summary").click();
  const state = async (id, value) => {
    try {
      await p.locator("#" + id + '[data-state="' + value + '"]').waitFor();
    } catch (err) {
      console.error(await p.locator("#aiMenu").innerText(), errors);
      throw err;
    }
  };
  const reset = () => p.locator("#checkAI").click();
  const login = async id => {
    const wait = context.waitForEvent("page", { timeout: 5000 });
    await p.locator("#" + id).click();
    const popup = await wait;
    popup.setDefaultTimeout(6000);
    await popup.waitForURL(editor.origin + "/**");
    await popup.locator("#notice").filter({ hasText: /먼저 연 뒤|연결됐어요/ }).waitFor();
    const notice = await popup.locator("#notice").textContent();
    assert.equal(await popup.evaluate(() => location.hash), "");
    await popup.close();
    return notice;
  };
  return { context, editor, p, state, reset, login, disconnect: () => { offline = true; } };
};

try {
  const a = await view(390, true, { codex: "signed_out", claude: "connected" });
  const b = await view(320, false, { codex: "other", claude: "install" });
  await a.state("loginChatGPT", "signed_out");
  await a.state("loginClaude", "connected");
  await b.state("loginChatGPT", "other");
  await b.state("loginClaude", "install");
  assert(await b.p.locator("#loginClaude").isDisabled());
  assert.match(await a.login("loginChatGPT"), /먼저 연 뒤/);
  assert.deepEqual(launches, []);
  const pair = await a.context.newPage();
  await pair.goto(a.editor.link);
  await pair.close();
  assert.match(await a.login("loginChatGPT"), /연결됐어요/);
  await a.reset();
  await a.state("loginChatGPT", "connected");
  await b.reset();
  await b.state("loginChatGPT", "other");
  assert.deepEqual(launches, [[390,"codex"]]);
  for (const { p } of [a, b]) {
    const rect = await p.locator("#aiMenu").boundingBox();
    assert(rect.x >= 0 && rect.x + rect.width <= p.viewportSize().width);
    assert(await p.locator("#aiMenu").evaluate(el => el.scrollWidth <= el.clientWidth));
  }
  b.disconnect();
  await b.reset();
  await b.state("loginClaude", "offline");
  assert(await b.p.locator("#loginChatGPT").isDisabled());
  assert.match(await b.p.locator("#aiHelp").innerText(), /npm run edit/);
  assert.deepEqual(errors, []);
  console.log("PASS separate devices, CLI pairing, provider isolation, offline help and 320/390 widths");
} finally {
  await browser.close();
  for (const editor of devices) {
    editor.close();
    editor.server.closeAllConnections();
  }
}
