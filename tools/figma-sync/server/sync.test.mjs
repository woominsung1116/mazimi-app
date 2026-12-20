import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { canvasCode, fileKey, currentPageId, sectionId } from "./render.mjs";
import { deliver, placements } from "./sync.mjs";

const pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
const json = (value) => ({ content: [{ type: "text", text: JSON.stringify(value) }] });
const demo = () => ({
  kind: "preview",
  ref: randomUUID(),
  id: "detail-002-390",
  w: 1,
  h: 1,
  label: "혜택 상세",
  step: "자격 조건",
  before: pixel,
  after: pixel,
});
function local(t) {
  const dir = mkdtempSync(join(tmpdir(), "mazimi-placements-"));
  t.after(() => rmSync(dir, { force: true, recursive: true }));
  const file = join(dir, "placements.json");
  return { file, store: placements(file) };
}

test("only the visible copy is passed to the isolated Figma function as data", async () => {
  const value = {
    ...demo(),
    label: '"); throw Error("code"); //',
    password: "confidential",
    silent: "private",
  };
  const code = canvasCode(value, null);
  assert(!code.includes("confidential") && !code.includes(pixel) && !code.includes(value.ref));
  // A read-only substitute for the remote Plugin API verifies the page
  // and section guards before any operations can create a layer.
  const figma = { getNodeByIdAsync: async () => ({ id: "1:1", type: "FRAME" }) };
  const invoke = Object.getPrototypeOf(async () => {}).constructor;
  await assert.rejects(new invoke("figma", code)(figma), /Admin page missing/);
});
test("a partial upload retries the correct fills, keeps one frame, and remembers the ack", async (t) => {
  const item = demo(),
    { file, store } = local(t);
  const frame = { section: sectionId, host: "9:20", content: "9:21", assets: ["9:22", "9:23"] };
  let views = 0,
    canvases = 0,
    uploads = 0;
  const client = {
    async tool(name, args) {
      assert.equal(args.fileKey, fileKey);
      if (name === "use_figma") {
        if (canvases === 0) {
          canvases++;
          return json(frame);
        }
        views++;
        return json({ ...frame, owned: true, images: ["9:22"] });
      }
      assert.equal(name, "upload_assets");
      assert.equal(args.currentPageId, currentPageId);
      assert.deepEqual(args.nodeIds, frame.assets);
      return json({
        uploads: frame.assets.map((targetNodeId) => ({
          targetNodeId,
          submitUrl: "https://mcp.figma.com/example/" + targetNodeId,
        })),
      });
    },
  };
  const send = async (url, init) => {
    assert.equal(init.redirect, "error");
    assert.deepEqual(init.body, Buffer.from(pixel, "base64"));
    uploads++;
    if (uploads === 2) return { ok: false };
    return {
      ok: true,
      json: async () => ({ success: true, placedOnNodeId: url.pathname.split("/").at(-1) }),
    };
  };
  await assert.rejects(deliver({ client, item, store, send }), /placement failed/);
  assert.equal(await deliver({ client, item, store: placements(file), send }), sectionId);
  assert.equal(await deliver({ client, item, store: placements(file), send }), sectionId);
  assert.deepEqual([canvases, views, uploads], [1, 1, 4]);
  const disk = readFileSync(file, "utf8");
  assert(!disk.includes(pixel) && !disk.includes(item.label) && !disk.includes("https:"));
});
test("asset uploads stay on Figma and cannot be redirected to unrelated layers", async (t) => {
  const { store } = local(t);
  for (const [targetNodeId, submitUrl] of [
    ["9:22", "https://mcp.figma.com.invalid/"],
    ["9:45", "https://mcp.figma.com/example"],
  ]) {
    const item = {
      kind: "campaign",
      id: randomUUID(),
      ref: randomUUID(),
      surface: "home",
      state: "draft",
      questions: [{}],
      picture: pixel,
    };
    const client = {
      tool: async (name) =>
        json(
          name === "use_figma"
            ? { section: sectionId, host: "9:20", content: "9:21", assets: ["9:22"] }
            : { uploads: [{ targetNodeId, submitUrl }] },
        ),
    };
    let sent = false;
    await assert.rejects(
      deliver({
        client,
        item,
        store,
        send: () => {
          sent = true;
        },
      }),
      /Invalid design operation/,
    );
    assert(!sent);
  }
});
test("a discard is idempotent and can only refer to a previously managed campaign", async (t) => {
  const { store } = local(t),
    item = { kind: "campaign", id: randomUUID(), ref: randomUUID(), state: "discarded" };
  let calls = 0;
  const client = {
    tool: async (name, { code }) => {
      calls++;
      assert.equal(name, "use_figma");
      assert(code.includes("8:1") && code.includes("8:2"));
      return json({ section: sectionId });
    },
  };
  await deliver({ client, store, item });
  assert.equal(calls, 0);
  store.save("campaign-" + item.id, { host: "8:1", content: "8:2", ref: randomUUID(), done: true });
  await deliver({ client, store, item });
  await deliver({ client, store, item });
  assert.equal(calls, 1);
});
