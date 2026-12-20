import { execFile } from "node:child_process";
import { mkdir, writeFile, access, stat } from "node:fs/promises";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { chromium } from "playwright";
import { serve } from "../design/fixtures.mjs";
import { device } from "./fixture.mjs";
import { CheckError, exercise } from "./scenarios.mjs";
import { cases, lookup } from "./catalog.mjs";
import { guestDevice, searchGuest } from "./lookup.mjs";

const auditScript = fileURLToPath(new URL("audit.py", import.meta.url));
const exec = promisify(execFile);
const abort = () => new Error("aborted");
const now = () => Date.now();
const escape = (txt) =>
  String(txt)
    .replace(/[\u0000-\u0008\u000b-\u001f]/g, "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
const labelNumber = (index) => String(index + 1).padStart(3, "0");

async function screenTree(page) {
  const rows = await page.evaluate(() => {
    const nodes = document.body.querySelectorAll("button, [aria-label], [role], div, span");
    const out = [];
    for (const node of nodes) {
      const label = node.getAttribute("aria-label") || (!node.childElementCount && node.textContent) || "";
      if (!label.trim() || node.closest('[aria-hidden="true"],input,textarea,script,style')) continue;
      const { top, left, right, bottom, width, height } = node.getBoundingClientRect();
      if (
        bottom <= 0 ||
        right <= 0 ||
        left >= innerWidth ||
        top >= innerHeight ||
        width < 1 ||
        height < 1 ||
        !node.checkVisibility({ opacityProperty: true, visibilityProperty: true })
      )
        continue;
      const bounds = [left, top, right, bottom].map((n) => Math.round(n));
      out.push({
        bounds,
        label: label.trim().slice(0, 90),
        role: node.getAttribute("role") || node.tagName,
        selected: node.matches('[aria-selected="true"],[aria-pressed="true"]'),
        tap: !!node.closest('button,[role="button"],[role="tab"],a'),
      });
      if (out.length >= 140) break;
    }
    return out;
  });
  return (
    "<hierarchy>" +
    rows
      .map(
        ({ bounds: [x, y, r, b], role, label, tap, selected }) =>
          `<node class="${escape(role)}" text="${escape(label)}" bounds="[${x},${y}][${r},${b}]" clickable="${tap}" selected="${selected}"/>`,
      )
      .join("") +
    "</hierarchy>"
  );
}

async function collect(page, folder, job, action, success) {
  const seq = job.frames.length;
  const nn = labelNumber(seq);
  const xml = await screenTree(page);
  const bytes = await page.screenshot({ caret: "hide", timeout: 4000 });
  if (bytes.length > 2_500_000) throw new CheckError("저장할 화면의 크기를 확인해 주세요.");
  await Promise.all([
    writeFile(join(folder, nn + ".png"), bytes, { flag: "wx" }),
    writeFile(join(folder, nn + ".xml"), xml, { flag: "wx" }),
  ]);
  job.frames.push({ nn, label: (job.key === "lookup" ? lookup : cases[job.key]).steps[seq] || job.label, action, success, time: now() });
}

async function trace(folder, job) {
  if (!job.frames.length) return;
  const steps = job.frames.map((f, i) => ({
    id: "step-" + (i + 1),
    action: f.action,
    evidence: { screen: f.nn },
    success: f.success,
  }));
  const trace = {
    schema: "ecr.trace/0",
    adapter: { id: "mazimi-web" },
    id: job.key,
    persona: { id: job.owner, goal: job.label, context: { platform: "web" } },
    steps,
    evidence: { lastScreen: job.frames.at(-1).nn },
  };
  await writeFile(join(folder, "trace.json"), JSON.stringify(trace), { flag: "wx" });
}
export async function review(run, folder) {
  const { stdout } = await exec("python3", ["-I", "-B", auditScript, folder], {
    timeout: 12000,
    maxBuffer: 65536,
    env: { PATH: process.env.PATH, MAT_ROOT: process.env.MAT_ROOT },
  });
  const groups = JSON.parse(stdout);
  for (const j of run.jobs) {
    if (!j.frames.length && j.status !== "passed") continue;
    if (!Object.hasOwn(groups, j.key) || groups[j.key].length !== j.frames.length)
      throw new Error("missing");
    for (const [idx, f] of j.frames.entries()) {
      const group = groups[j.key][idx];
      if (!/^g\d{1,3}$/.test(group)) throw new Error("group");
      const file = await stat(join(folder, j.key, f.nn + ".png"));
      if (file.size < 100 || !file.isFile()) throw new Error("image");
      f.group = group;
    }
    if (j.status === "passed" && (j.total !== j.frames.length || j.frames.some((f) => !f.success)))
      throw new Error("partial");
  }
}

async function task({ browser, base, job, run, folder, signal, update }) {
  const dir = join(folder, job.key);
  const real = job.key === "lookup";
  let state,
    page,
    expired = false,
    failed = false;
  let current = { kind: "inspect" };
  const stop = () => {
    void state?.ctx.close().catch(() => {});
  };
  const timer = setTimeout(() => {
    expired = true;
    stop();
  }, real ? 60_000 : 35_000);
  const ensure = () => {
    if (signal.aborted) throw abort();
    if (expired) throw new CheckError("이 화면을 여는 데 시간이 오래 걸렸어요.");
  };
  signal.addEventListener("abort", stop, { once: true });
  job.status = "running";
  job.began = now();
  update();
  try {
    await mkdir(dir);
    state = real ? await guestDevice(browser, base, run.width, run.query) : await device(browser, base, job.key, run.width);
    ensure();
    page = await state.ctx.newPage();
    page.setDefaultTimeout(5800);
    page.setDefaultNavigationTimeout(11500);
    const scenario = real ? searchGuest : exercise;
    await scenario({
      run,
      key: job.key,
      base,
      state,
      page,
      check: async (kind, step, target) => {
        current = { kind, ...(target ? { target: { text: target } } : {}) };
        ensure();
        await step();
        await page.waitForTimeout(285);
        if (state.errors.length) throw new CheckError("화면을 여는 중 앱 오류가 발생했어요.");
        await collect(page, dir, job, current, true);
        ensure();
        update();
      },
    });
    ensure();
    if (job.frames.length !== job.total || state.errors.length)
      throw new CheckError("처음부터 끝까지 확인할 수 없었어요.");
  } catch (e) {
    failed = true;
    if (!signal.aborted) {
      job.reason = expired
        ? "화면이 제시간에 열리지 않았어요."
        : e instanceof CheckError
          ? e.message
          : "예상한 화면이 나타나지 않았어요.";
      job.at = Math.min(job.frames.length + 1, job.total);
      if (page && !page.isClosed() && job.frames.length < job.total)
        await collect(page, dir, job, current, false).catch(() => {});
    }
  } finally {
    clearTimeout(timer);
    signal.removeEventListener("abort", stop);
    await state?.ctx.close().catch(() => {});
    if (!signal.aborted)
      await trace(dir, job).catch(() => {
        failed = true;
        job.reason = "검사 기록을 저장하지 못했어요.";
      });
    job.status = signal.aborted ? "cancelled" : failed ? "failed" : "passed";
    job.ended = now();
    update();
  }
}

export function failRun(run, reason) {
  for (const j of run.jobs) {
    if (j.status === "failed" || j.status === "cancelled" || j.status === "blocked") continue;
    j.status = j.status === "waiting" ? "blocked" : "failed";
    j.reason = reason;
  }
  if (!run.jobs.some((j) => j.status === "failed")) {
    run.jobs[0].status = "failed";
    run.jobs[0].reason = reason;
  }
  run.status = "failed";
}
export function cancelRun(run) {
  run.status = "cancelled";
  for (const j of run.jobs) if (["waiting", "running"].includes(j.status)) j.status = "cancelled";
  run.ended = now();
}

/** One isolated context at a time. Only the guest search can access public catalogue data. */
export async function execute(
  run,
  { folder, web, update = () => {}, signal = new AbortController().signal },
) {
  let site, browser;
  const stop = () => {
    void browser?.close().catch(() => {});
  };
  signal.addEventListener("abort", stop, { once: true });
  try {
    run.began = now();
    run.status = "running";
    update();
    await access(join(web, "index.html"));
    await mkdir(folder, { recursive: true });
    if (signal.aborted) throw abort();
    site = await serve(resolve(web));
    browser = await chromium.launch({
      executablePath: process.env.QA_CHROME || undefined,
      timeout: 15000,
      args: ["--disable-background-networking", "--disable-sync", "--no-first-run"],
    });
    const passed = new Set(run.reused || []);
    for (const job of run.jobs) {
      if (signal.aborted) throw abort();
      if (!job.needs.every((id) => passed.has(id))) {
        job.status = "blocked";
        job.reason = "홈을 확인한 뒤 다시 검사해 주세요.";
        update();
        continue;
      }
      await task({ browser, base: site.base, job, run, folder, signal, update });
      if (job.status === "passed") passed.add(job.key);
    }
    if (signal.aborted) throw abort();
    run.status = "review";
    update();
    await review(run, folder);
    run.status = run.jobs.every((j) => j.status === "passed") ? "passed" : "failed";
  } catch {
    if (!signal.aborted)
      failRun(
        run,
        run.status === "review"
          ? "화면 기록이 빠져 결과를 확인할 수 없어요."
          : "테스트 기기를 열 수 없어요.",
      );
  } finally {
    signal.removeEventListener("abort", stop);
    await browser?.close().catch(() => {});
    await site?.close().catch(() => {});
    if (signal.aborted) cancelRun(run);
    run.ended = now();
    update();
  }
}
