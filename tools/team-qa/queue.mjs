import { randomUUID, createHash } from "node:crypto";
import * as fs from "node:fs";
import { join, resolve } from "node:path";
import { buildRun, cases, lookupText, retrySelection } from "./catalog.mjs";
import { execute, failRun, cancelRun } from "./runner.mjs";

export const uuid = /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/;
export const live = (status) => ["queued", "running", "review"].includes(status);
export class Refused extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}
// A tester group may cover several distinct states, such as a survey over the home screen.
// Compare the actual captures within each path, including history from earlier releases.
// Keep the fingerprint private and read each completed image at most once.
const images = new WeakMap();
function visibleFrames(folder, key, frames) {
  const first = new Map();
  return frames.map((frame) => {
    const { nn, label, success, time, group } = frame;
    if (!images.has(frame)) {
      let fingerprint;
      try {
        if (/^\d{3}$/.test(nn) && typeof nn === "string" && (key === "lookup" || Object.hasOwn(cases, key))) {
          const path = join(folder, key, nn + ".png");
          const stat = fs.lstatSync(path);
          if (stat.isFile() && stat.size > 0 && stat.size <= 2_500_000)
            fingerprint = createHash("sha256").update(fs.readFileSync(path)).digest("hex");
        }
      } catch {
        // Keep a missing capture as a separate step. Its original failure remains visible.
      }
      images.set(frame, fingerprint);
    }
    const fingerprint = images.get(frame);
    if (fingerprint && !first.has(fingerprint)) first.set(fingerprint, nn);
    return { nn, label, success, time, group, view: first.get(fingerprint) || nn };
  });
}
function publicRun(run, owner, folder) {
  const { id, revision, status, created, began, ended, width, title, jobs, retryOf } = run;
  const total = jobs.reduce((sum, j) => sum + j.total, 0);
  const checked = jobs.reduce((sum, j) => sum + j.frames.length, 0);
  const passed = jobs.filter((j) => j.status === "passed").length;
  const nfailed = jobs.filter((j) => j.status === "failed").length;
  const item = {
    id,
    revision,
    status,
    created,
    began,
    ended,
    width,
    title,
    total,
    checked,
    passed,
    nfailed,
    count: jobs.length,
    retryOf,
    mine: owner === run.owner,
    ...(run.query ? { query: run.query } : {}),
    ...(run.query && status === "passed" && Number.isSafeInteger(run.hits) ? { hits: run.hits } : {}),
  };
  if (folder)
    item.jobs = jobs.map(({ key, label, status, total, frames, reason, owner: role, at }) => ({
      key,
      label,
      status,
      total,
      role,
      reason,
      at,
      frames: visibleFrames(folder, key, frames),
    }));
  return item;
}

/** One team queue. The browser session may stop only its own work. */
export class RunQueue {
  constructor({ root, web, revision, runner = execute, limit = 10, onChange = () => {} }) {
    this.root = resolve(root, "runs");
    this.web = web;
    this.revision = revision;
    this.runner = runner;
    this.limit = limit;
    this.onChange = onChange;
    this.active = null;
    this.stopped = false;
    this.records = [];
    this.cursor = Date.now();
    fs.mkdirSync(this.root, { recursive: true, mode: 0o700 });
    for (const entry of fs.readdirSync(this.root, { withFileTypes: true })) {
      if (!entry.isDirectory() || !uuid.test(entry.name)) continue;
      try {
        const rec = JSON.parse(fs.readFileSync(join(this.root, entry.name, "run.json"), "utf8"));
        if (
          rec.id !== entry.name ||
          !Array.isArray(rec.jobs) ||
          (rec.query !== undefined
            ? !lookupText(rec.query) || rec.jobs.length !== 1 || rec.jobs[0].key !== "lookup"
            : rec.jobs.some((j) => !Object.hasOwn(cases, j.key))) ||
          rec.jobs.some((j) => !Array.isArray(j.frames))
        )
          continue;
        if (live(rec.status)) {
          cancelRun(rec);
          this.save(rec);
        }
        this.records.push(rec);
      } catch {
        /* Only completely written summaries may appear. */
      }
    }
    this.records.sort((a, b) => b.created - a.created);
    this.trim();
  }
  folder(run) {
    return join(this.root, run.id);
  }
  save(run) {
    const dir = this.folder(run);
    fs.writeFileSync(join(dir, "run.next"), JSON.stringify(run), { mode: 0o600 });
    fs.renameSync(join(dir, "run.next"), join(dir, "run.json"));
  }
  changed() {
    this.cursor++;
    this.onChange(this.cursor);
  }
  trim() {
    const done = this.records.filter((r) => !live(r.status));
    for (const r of done.slice(this.limit)) {
      this.records.splice(this.records.indexOf(r), 1);
      if (uuid.test(r.id)) fs.rmSync(this.folder(r), { recursive: true, force: true });
    }
  }
  get(id) {
    const r = this.records.find((r) => r.id === id);
    if (!r) throw new Refused(404, "기록이 없거나 보관 기간이 지났어요.");
    return r;
  }
  list(owner) {
    return {
      revision: this.revision,
      cursor: this.cursor,
      current: this.active?.run.id,
      runs: this.records.map((r) => publicRun(r, owner)),
    };
  }
  detail(id, owner) {
    const run = this.get(id);
    return publicRun(run, owner, this.folder(run));
  }
  start({ owner, selected, query, width = 390, previous }) {
    if (this.stopped) throw new Refused(503, "테스트를 다시 준비하고 있어요.");
    const liveRuns = this.records.filter((r) => live(r.status));
    if (liveRuns.some((r) => r.owner === owner))
      throw new Refused(409, "요청한 검사가 끝나면 다시 시작해 주세요.");
    if (liveRuns.length >= 4) throw new Refused(429, "대기가 길어요. 잠시 후에 다시 시도해 주세요.");
    if (previous) {
      if (previous.status !== "failed") throw new Refused(409, "다시 확인할 실패 항목이 없어요.");
      query = previous.query;
      selected = query ? undefined : retrySelection(previous);
      width = previous.width;
    }
    let run;
    try {
      run = buildRun({ id: randomUUID(), owner, width, previous, selected, query, revision: this.revision });
    } catch {
      throw new Refused(400, query !== undefined ? "개인정보나 링크를 빼고 검색어를 80자 안으로 적어 주세요." : "확인할 항목을 골라 주세요.");
    }
    fs.mkdirSync(this.folder(run), { mode: 0o700 });
    this.save(run);
    this.records.unshift(run);
    this.changed();
    this.pump();
    return publicRun(run, owner);
  }
  cancel(id, owner) {
    const run = this.get(id);
    if (owner !== run.owner) throw new Refused(403, "직접 요청한 검사만 멈출 수 있어요.");
    if (!live(run.status)) throw new Refused(409, "이미 끝난 검사입니다.");
    if (this.active?.run === run) this.active.controller.abort();
    else {
      cancelRun(run);
      this.save(run);
      this.trim();
      this.changed();
    }
  }
  async pump() {
    if (this.stopped || this.active) return;
    const run = this.records.findLast((r) => r.status === "queued");
    if (!run) return;
    const controller = new AbortController();
    this.active = { run, controller };
    try {
      await this.runner(run, {
        folder: this.folder(run),
        web: this.web,
        signal: controller.signal,
        update: () => this.changed(),
      });
      if (live(run.status)) failRun(run, "기록 검사가 끝나지 않았어요.");
    } catch {
      failRun(run, "검사를 마칠 수 없었어요.");
    } finally {
      if (controller.signal.aborted) cancelRun(run);
      run.ended ??= Date.now();
      this.active = null;
      try {
        this.save(run);
        this.trim();
      } catch {
        this.stopped = true;
        failRun(run, "저장 공간을 확인해 주세요.");
      }
      this.changed();
      queueMicrotask(() => this.pump());
    }
  }
  close() {
    this.stopped = true;
    this.active?.controller.abort();
  }
}
