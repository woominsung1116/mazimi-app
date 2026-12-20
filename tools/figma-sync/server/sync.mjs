import { readFileSync, writeFileSync, renameSync, existsSync } from "node:fs";
import { request } from "node:http";
import { canvasCode, currentPageId, fileKey, sectionId } from "./render.mjs";

const site = new URL("https://mazimi-qa.tail874359.ts.net");
const node = (value) => typeof value === "string" && /^\d{1,14}:\d{1,14}$/.test(value);
const uuid = (value) => typeof value === "string" && /^[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/.test(value);
function requireValue(ok) {
  if (!ok) throw Error("Invalid design operation");
}

// Docker's internal-only board network. Neither side sends authorization to
// the public Funnel. Do not follow redirects or accept a URL from a job.
export function inbox(secret) {
  if (!/^[\w-]{43}$/.test(secret)) throw Error("Missing private board configuration");
  return async (action, payload = {}) => {
    requireValue(["next", "failed", "ack"].includes(action));
    const body = Buffer.from(JSON.stringify(payload));
    return new Promise((resolve, reject) => {
      const req = request(
        {
          hostname: "mazimi-team-qa",
          port: 8790,
          path: "/internal/figma/" + action,
          method: "POST",
          headers: {
            Host: site.host,
            Origin: site.origin,
            "X-Mazimi-Bridge": secret,
            "Content-Type": "application/json",
            "Content-Length": body.length,
          },
          signal: AbortSignal.timeout(10000),
        },
        (response) => {
          const chunks = [];
          let n = 0;
          response.on("error", reject);
          response.on("data", (chunk) => {
            n += chunk.length;
            if (n > 7600000) response.destroy(Error("Design payload too large"));
            else chunks.push(chunk);
          });
          response.on("end", () => {
            try {
              requireValue(response.statusCode === 200);
              resolve(JSON.parse(Buffer.concat(chunks).toString("utf8")));
            } catch {
              reject(Error("Private board response invalid"));
            }
          });
        },
      );
      req.on("error", reject);
      req.end(body);
    });
  };
}

export function placements(file) {
  const state = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : {};
  return {
    get(key) {
      return Object.hasOwn(state, key) ? state[key] : undefined;
    },
    save(key, entry) {
      const next = { ...state };
      if (entry) next[key] = entry;
      else delete next[key];
      writeFileSync(file + ".new", JSON.stringify(next), { mode: 0o600, flush: true });
      renameSync(file + ".new", file);
      if (entry) state[key] = entry;
      else delete state[key];
    },
  };
}

function details(reply) {
  if (reply?.isError) throw Error("Figma operation refused");
  for (const bit of reply?.content || []) {
    if (bit.type !== "text") continue;
    try {
      return JSON.parse(bit.text);
    } catch {
      /* non-JSON instructions */
    }
  }
  throw Error("Missing Figma response");
}

async function canvas(client, item, previous, inspect = false) {
  const code = canvasCode(item, previous, inspect);
  requireValue(Buffer.byteLength(code) < 90000);
  const result = details(
    await client.tool("use_figma", {
      fileKey,
      code,
      description: inspect
        ? "마지미 공용 미리보기의 이전 반영 상태 확인"
        : item.kind === "preview"
          ? "관리자가 재검사한 앱 화면의 수정 전후 비교 반영"
          : "저장한 배너 또는 퀵 팝업을 마지미 공용 미리보기에 반영",
      skillNames: "resource:figma-use,resource:figma-generate-design",
    }),
  );
  requireValue(result?.section === sectionId);
  return result;
}

function png(value) {
  requireValue(typeof value === "string" && value.length < 3500000);
  const bytes = Buffer.from(value, "base64");
  requireValue(bytes.length > 44 && bytes.subarray(0, 8).toString("hex") === "89504e470d0a1a0a");
  return bytes;
}

async function upload(client, targets, images, send) {
  if (!images.length) return;
  const { uploads } = details(
    await client.tool("upload_assets", {
      fileKey,
      currentPageId,
      count: images.length,
      nodeIds: targets,
      scaleMode: "FIT",
    }),
  );
  requireValue(Array.isArray(uploads) && uploads.length === targets.length);
  for (let i = 0; i < targets.length; i++) {
    const { targetNodeId, submitUrl } = uploads[i];
    requireValue(targetNodeId === targets[i]);
    const url = new URL(submitUrl);
    requireValue(url.origin === "https://mcp.figma.com" && !url.username && !url.password);
    const response = await send(url, {
      method: "POST",
      body: images[i],
      headers: { "Content-Type": "image/png" },
      redirect: "error",
      signal: AbortSignal.timeout(35000),
    });
    if (!response.ok) throw Error("Asset placement failed");
    const data = await response.json();
    requireValue(data?.success === true && data.placedOnNodeId === targets[i]);
  }
}

export async function deliver({ client, store, item, send = fetch }) {
  requireValue(uuid(item.ref));
  const preview = item.kind === "preview";
  const erase = !preview && ["ended", "discarded"].includes(item.state);
  if (preview) {
    requireValue(typeof item.id === "string" && /^[a-zA-Z0-9_-]{1,96}$/.test(item.id));
    requireValue(
      Number.isInteger(item.w) &&
        item.w > 0 &&
        item.w <= 1600 &&
        Number.isInteger(item.h) &&
        item.h > 0 &&
        item.h <= 3200,
    );
  } else {
    requireValue(item.kind === "campaign" && uuid(item.id));
    if (!erase)
      requireValue(
        ["draft", "published"].includes(item.state) &&
          ["home", "interest"].includes(item.surface) &&
          item.questions?.length > 0 &&
          item.questions.length <= 21,
      );
  }
  const key = item.kind + "-" + item.id;
  let previous = store.get(key);
  if (erase && !previous) return sectionId;
  if (previous?.ref === item.ref && previous.done) return sectionId;
  const images = preview
    ? [png(item.before), png(item.after)]
    : !erase && item.surface === "home"
      ? [png(item.picture)]
      : [];
  let current;
  if (previous?.attempt) {
    // A failed canvas write, a timeout or an interrupted upload must be
    // reconciled with a fresh canvas read before any further mutation.
    const view = await canvas(client, item, previous, true);
    if (
      previous.ref === item.ref &&
      previous.pending &&
      view.owned &&
      view.host === previous.host &&
      view.content === previous.content
    ) {
      current = previous;
      if (current.assets.length && current.assets.every((id) => view.images.includes(id))) {
        store.save(key, { host: current.host, content: current.content, ref: item.ref, done: true });
        return sectionId;
      }
    }
  }
  if (!current) {
    store.save(key, { host: previous?.host, content: previous?.content, attempt: true });
    const change = await canvas(client, item, previous);
    if (erase) {
      store.save(key, null);
      return sectionId;
    }
    requireValue(
      node(change.host) &&
        node(change.content) &&
        Array.isArray(change.assets) &&
        change.assets.length === images.length &&
        change.assets.every(node),
    );
    current = {
      ref: item.ref,
      host: change.host,
      content: change.content,
      assets: change.assets,
      attempt: true,
      pending: true,
    };
    store.save(key, current);
  }
  requireValue(current.assets.length === images.length && current.assets.every(node));
  await upload(client, current.assets, images, send);
  store.save(key, { host: current.host, content: current.content, ref: item.ref, done: true });
  return sectionId;
}
