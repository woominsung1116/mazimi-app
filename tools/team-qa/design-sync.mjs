// The public invitation has no authority over the design file. Only the
// private, admin-checked web service can supply campaigns or issue a scoped
// upload ticket. A separate server, authenticated on the internal network,
// is the sole consumer. Figma credentials never reach this service.
import { createHash, randomBytes, randomUUID, timingSafeEqual } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  writeFileSync,
  unlinkSync,
  readdirSync,
} from "node:fs";
import { join } from "node:path";
import { Refused, uuid, live } from "./queue.mjs";
import { cases } from "./catalog.mjs";

const artFiles = {
  benefit: "figma/benefit.png",
  books: "figma/student-enrolled.png",
  welcome: "figma/welcome.png",
  policy: "categories/policy.png",
};
const token = () => randomBytes(32).toString("base64url");
const digest = (value) => createHash("sha256").update(value).digest("hex");
const equal = (a, b) =>
  typeof a === "string" &&
  typeof b === "string" &&
  /^[a-zA-Z0-9_-]+$/.test(a) &&
  a.length === b.length &&
  timingSafeEqual(Buffer.from(a), Buffer.from(b));
const denied = () => {
  throw new Refused(403, "연결을 확인해 주세요.");
};
const valid = (value) => {
  if (!value) throw new Refused(400, "화면 정보를 확인해 주세요.");
};
const plain = (value, limit) =>
  typeof value === "string" && value.trim().length && Array.from(value).length <= limit;
const hasToken = (value) => typeof value === "string" && /^[\w-]{43}$/.test(value);

function campaign(data) {
  const { id, revision, state, surface, title, caption, art, questions } = data;
  valid(typeof id === "string" && uuid.test(id) && Number.isSafeInteger(revision) && revision > 0);
  const item = { kind: "campaign", id, revision, state };
  if (state === "discarded" || state === "ended") return item;
  valid(["draft", "published"].includes(state) && ["home", "interest"].includes(surface));
  valid(plain(title, 26) && plain(caption, 12) && ["policy", "benefit", "books", "welcome"].includes(art));
  valid(
    Array.isArray(questions) &&
      questions.length > 0 &&
      questions.length <= (surface === "interest" ? 1 : 21),
  );
  return {
    ...item,
    surface,
    title,
    caption,
    art,
    questions: questions.map(({ text, options, next }, i) => {
      valid(
        plain(text, 45) &&
          Array.isArray(options) &&
          options.length === 4 &&
          options.every((v) => plain(v, 16)),
      );
      valid(
        Array.isArray(next) &&
          next.length === 4 &&
          next.every((n) => n === null || (Number.isInteger(n) && n > i && n < questions.length)),
      );
      return { text, options, next };
    }),
  };
}

function image(bytes) {
  valid(
    bytes.length > 45 &&
      bytes.length <= 2500000 &&
      bytes.subarray(0, 16).toString("hex") === "89504e470d0a1a0a0000000d49484452" &&
      bytes.subarray(-12).toString("hex") === "0000000049454e44ae426082",
  );
  const w = bytes.readUInt32BE(16),
    h = bytes.readUInt32BE(20);
  valid(w > 0 && w <= 1600 && h > 0 && h <= 3200);
  return { w, h };
}

export function createDesignSync({ root, queue, bridge, now = Date.now }) {
  const enabled = hasToken(bridge);
  const dir = join(root, "figma"),
    file = join(dir, "queue.json");
  let state = { orders: [], versions: {} },
    lastSeen = 0;
  const tickets = new Map();
  const target = (ref) => join(dir, ref + ".json");
  if (enabled) {
    mkdirSync(dir, { recursive: true, mode: 0o700 });
    if (existsSync(file)) state = JSON.parse(readFileSync(file, "utf8"));
    for (const name of readdirSync(dir)) {
      if (
        uuid.test(name.slice(0, -5)) &&
        name.endsWith(".json") &&
        !state.orders.some((o) => o.ref === name.slice(0, -5))
      )
        unlinkSync(join(dir, name));
    }
  }
  function save(next) {
    writeFileSync(file + ".new", JSON.stringify(next), { mode: 0o600 });
    renameSync(file + ".new", file);
    const keep = new Set(next.orders.map((o) => o.ref));
    const prior = state;
    state = next;
    for (const { ref } of prior.orders)
      if (!keep.has(ref)) {
        try {
          unlinkSync(target(ref));
        } catch (e) {
          if (e.code !== "ENOENT") throw e;
        }
      }
  }
  function enqueue(item) {
    const { kind, id, revision } = item;
    const key = kind + "-" + id;
    if (kind === "campaign" && revision <= (state.versions[id] || 0)) return;
    const orders = state.orders.filter((o) => o.key !== key);
    if (orders.length >= 120 || (kind === "preview" && orders.filter((o) => o.preview).length >= 16))
      throw new Refused(503, "먼저 피그마에서 대기 중인 변경을 반영해 주세요.");
    const ref = randomUUID();
    writeFileSync(target(ref), JSON.stringify({ ref, ...item }), { flag: "wx", mode: 0o600 });
    orders.push({ key, ref, preview: kind === "preview" });
    const versions = kind === "campaign" ? { ...state.versions, [id]: revision } : state.versions;
    save({ ...state, orders, versions });
  }
  function status() {
    return {
      live: lastSeen > 0 && now() - lastSeen < 90000,
      failed: state.orders.some((o) => o.attempts > 0),
      pending: state.orders.length,
      node: state.node,
    };
  }
  function selection({ run, key, nn }) {
    valid(
      typeof run === "string" &&
        uuid.test(run) &&
        typeof key === "string" &&
        Object.hasOwn(cases, key) &&
        typeof nn === "string" &&
        /^\d{3}$/.test(nn),
    );
    const record = queue.get(run);
    const job = record.jobs.find((j) => j.key === key);
    valid(!live(record.status) && job?.frames.some((f) => f.nn === nn) && cases[key].steps[Number(nn) - 1]);
    return { record, job };
  }
  function internal(action, body, secret) {
    if (!enabled || !equal(secret, bridge)) denied();
    if (action === "status") return status();
    if (action === "campaign") {
      enqueue(campaign(body));
      return { status: "queued" };
    }
    if (action === "ticket") {
      const { run, key, nn } = body;
      selection({ run, key, nn });
      for (const [id, info] of tickets) if (now() >= info.expires) tickets.delete(id);
      if (tickets.size >= 100) throw new Refused(429, "잠시 뒤 다시 시도해 주세요.");
      const ticket = token();
      tickets.set(digest(ticket), { run, key, nn, expires: now() + 3600000, remaining: 8 });
      return { ticket, enabled: true };
    }
    if (action === "next") {
      lastSeen = now();
      const order = state.orders.find((o) => !o.defer || o.defer <= now());
      const item = order ? JSON.parse(readFileSync(target(order.ref), "utf8")) : null;
      if (item?.kind === "campaign" && item.surface === "home" && Object.hasOwn(artFiles, item.art)) {
        const packaged = new URL("./art/" + artFiles[item.art], import.meta.url);
        const asset = existsSync(packaged)
          ? packaged
          : new URL("../../apps/mobile/assets/" + artFiles[item.art], import.meta.url);
        item.picture = readFileSync(asset).toString("base64");
      }
      return { item };
    }
    if (action === "ack") {
      const { ref, node } = body;
      valid(
        typeof ref === "string" &&
          uuid.test(ref) &&
          typeof node === "string" &&
          /^\d{1,12}:\d{1,12}$/.test(node),
      );
      if (state.orders.some((o) => o.ref === ref))
        save({ ...state, node, orders: state.orders.filter((o) => o.ref !== ref) });
      return { ok: true };
    }
    if (action === "failed") {
      valid(typeof body.ref === "string" && uuid.test(body.ref));
      const orders = state.orders.map((o) => {
        if (o.ref !== body.ref) return o;
        const attempts = (o.attempts || 0) + 1;
        return { ...o, attempts, defer: now() + Math.min(900000, 10000 * 2 ** Math.min(attempts - 1, 7)) };
      });
      save({ ...state, orders });
      return { ok: true };
    }
    denied();
  }
  function external(action, body) {
    if (!enabled) denied();
    if (action === "preview") {
      if (!hasToken(body.ticket)) denied();
      const id = digest(body.ticket);
      const grant = tickets.get(id);
      if (
        !grant ||
        grant.expires <= now() ||
        grant.remaining <= 0 ||
        body.run !== grant.run ||
        body.key !== grant.key ||
        body.nn !== grant.nn
      )
        denied();
      const { record } = selection(grant);
      const { key, nn } = grant;
      valid(
        typeof body.image === "string" &&
          body.image.length <= 3333336 &&
          /^iVBORw0KGgo[A-Za-z0-9+/]+={0,2}$/.test(body.image),
      );
      const before = readFileSync(join(queue.folder(record), key, nn + ".png"));
      const source = image(before);
      const after = Buffer.from(body.image, "base64");
      const size = image(after);
      valid(size.w === source.w && size.h === source.h);
      enqueue({
        kind: "preview",
        id: key + "-" + nn + "-" + record.width,
        label: cases[key].label,
        step: cases[key].steps[Number(nn) - 1],
        ...size,
        before: before.toString("base64"),
        after: after.toString("base64"),
      });
      grant.remaining--;
      return { queued: true };
    }
    denied();
  }
  return { internal, external, enabled };
}
