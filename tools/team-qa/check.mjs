import { resolve, join } from "node:path";
import { randomUUID } from "node:crypto";
import { buildRun, ids } from "./catalog.mjs";
import { execute } from "./runner.mjs";

const args = process.argv.slice(2);
const web = resolve(process.env.QA_WEB || "../../releases/mobile-figma");
const root = resolve(process.env.QA_EVIDENCE || ".state/checks");
const run = buildRun({
  id: randomUUID(),
  selected: args.length ? args : ids,
  width: Number(process.env.QA_WIDTH || 390),
  owner: "local",
  revision: "local",
});
const folder = join(root, run.id);
const seen = new Set();
await execute(run, {
  folder,
  web,
  update: () => {
    for (const job of run.jobs)
      if (!seen.has(job.key) && !["waiting", "running"].includes(job.status)) {
        seen.add(job.key);
        console.log(job.key, job.status, job.frames.length, job.reason ?? "");
      }
  },
});
console.log(
  run.status,
  run.jobs.reduce((n, j) => n + j.frames.length, 0),
  "steps",
  folder,
);
process.exitCode = run.status === "passed" ? 0 : 1;
