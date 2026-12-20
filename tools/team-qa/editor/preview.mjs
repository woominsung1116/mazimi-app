// Container entrypoint. This has no network, mounts or credentials.
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { randomUUID } from "node:crypto";
import { buildRun } from "../catalog.mjs";
import { execute } from "../runner.mjs";
import { validFiles } from "./scope.mjs";
function result(value) {
  process.stdout.write(JSON.stringify(value));
}
async function run() {
  const { key, width, nn, files, tree } = JSON.parse(readFileSync(0, "utf8"));
  assert.equal(process.env.QA_MOBILE_TREE, tree);
  assert(validFiles(key, files) && /^\d{3}$/.test(nn));
  const test = buildRun({ id: randomUUID(), owner: "local", selected: [key], revision: tree, width });
  const cwd = "/srv/apps/mobile",
    web = "/tmp/web",
    folder = "/tmp/check";
  for (const f of files) writeFileSync(join(cwd, f.path), f.content, { encoding: "utf8", flush: true });
  const node = (args, timeout) =>
    execFileSync(process.execPath, args, {
      cwd,
      timeout,
      maxBuffer: 4 * 1024 * 1024,
      stdio: ["ignore", "pipe", "pipe"],
    });
  try {
    node(["node_modules/typescript/bin/tsc", "--noEmit", "--pretty", "false"], 110000);
  } catch (e) {
    const at = String(e.stdout).match(/(?:app|components)\/[^\n:]{1,124}\(\d+,\d+\): error TS\d+/)?.[0];
    return result({ status: "failed", reason: "코드 검사를 통과하지 못했어요.", at });
  }
  try {
    node(
      [
        "node_modules/expo/bin/cli",
        "export",
        "--platform",
        "web",
        "--output-dir",
        web,
        "--max-workers",
        "2",
      ],
      190000,
    );
  } catch {
    return result({ status: "failed", reason: "수정한 앱을 빌드하지 못했어요." });
  }
  await execute(test, { folder, web });
  const target = test.jobs.find((j) => j.key === key);
  const frame = target.frames.find((f) => f.nn === nn) ?? target.frames.at(-1);
  const problem = test.jobs.find((j) => j.status === "failed");
  const image = frame ? readFileSync(join(folder, key, frame.nn + ".png")).toString("base64") : undefined;
  result({
    status: test.status,
    reason: problem?.reason,
    at: problem?.at,
    frame: frame?.nn,
    image,
    steps: test.jobs.reduce((n, j) => n + j.frames.length, 0),
  });
}
await run();
