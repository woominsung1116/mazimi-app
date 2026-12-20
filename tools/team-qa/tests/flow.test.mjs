import test from "node:test";
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { mkdirSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { ids, cases, buildRun } from "../catalog.mjs";
import { RunQueue } from "../queue.mjs";
import { screenMap, arrow, card } from "../public/flow.mjs";

const num = (i) => String(i + 1).padStart(3, "0");
function runFor(selected = ids) {
  const run = buildRun({ id: randomUUID(), selected, owner: "person1", revision: "demo", width: 390 });
  for (const job of run.jobs) {
    job.frames = cases[job.key].steps.map((label, i) => ({
      nn: num(i),
      view: num(i),
      label,
      success: true,
      group: "g1",
    }));
    job.status = "passed";
  }
  run.status = "passed";
  return run;
}

test("홈에서 검사별로 나누고 그 안에서 실제로 기록된 순서만 잇는다", () => {
  const run = runFor();
  run.jobs[0].frames[1].view = "001";
  for (const narrow of [false, true]) {
    const graph = screenMap(run, "", narrow);
    assert.equal(graph.byStep.size, 40);
    assert.equal(graph.nodes.length, 39);
    assert.equal(graph.links.filter((l) => l.kind === "branch").length, 10);
    assert.equal(graph.links.filter((l) => l.kind === "next").length, 28);
    assert.deepEqual(
      graph.byStep.get(0).visits.map((v) => v.index),
      [0, 1],
    );
    assert.deepEqual(
      [...graph.byStep.keys()].sort((a, b) => a - b),
      Array.from({ length: 40 }, (_, i) => i),
    );
    for (const link of graph.links) {
      if (link.kind === "branch") {
        assert.equal(link.from.key, "start");
        assert.notEqual(link.to.key, "start");
      } else assert.equal(link.from.key, link.to.key);
      assert.doesNotMatch(arrow(link), /NaN|Infinity/);
    }
    for (const n of graph.nodes) {
      assert(n.x > graph.bounds.left && n.x < graph.bounds.right);
      assert(n.y > graph.bounds.top && n.y < graph.bounds.bottom);
      for (const m of graph.nodes) {
        if (m === n) continue;
        assert(Math.abs(n.x - m.x) > card.width || Math.abs(n.y - m.y) > card.height);
      }
    }
  }
});

test("같은 그룹 속 서로 다른 설문 화면을 유지하고 돌아간 화면은 한 번만 그린다", () => {
  const run = runFor(["survey", "detail"]);
  const job = run.jobs.find((j) => j.key === "detail");
  job.frames[3].view = "002";
  const survey = screenMap(run, "survey");
  assert.equal(survey.nodes.length, 5);
  assert.equal(survey.links.length, 4);
  const detail = screenMap(run, "detail");
  assert.equal(detail.nodes.length, 3);
  assert.equal(detail.links.at(-1).kind, "return");
  assert.equal(detail.links.at(-1).to.id, "detail-002");
  assert.deepEqual(
    detail.byStep.get(8).visits.map((v) => v.index),
    [8, 10],
  );
  assert.equal(detail.byStep.get(8), detail.byStep.get(10));
  assert.deepEqual([...detail.byStep.keys()], [7, 8, 10, 9]);
  assert.equal(
    detail.nodes.some((n) => n.key === "survey"),
    false,
  );
});

test("검사 전, 중지, 재검사에서 누락된 이동을 만들지 않는다", () => {
  const run = runFor(["branch", "popup"]);
  run.jobs.shift();
  run.jobs[0].frames.length = 1;
  run.jobs[0].frames[0].success = false;
  run.jobs[1].frames = [];
  const graph = screenMap(run);
  assert.equal(graph.links.length, 0);
  assert.equal(graph.nodes[0].failed, true);
  assert.equal(screenMap(run, "popup").nodes.length, 0);
  run.jobs[0].frames = [];
  assert.equal(screenMap(run).byStep.size, 0);
});

test("이전 검사 기록도 이미지가 같은 단계만 묶고 원본과 지문은 응답에 넣지 않는다", (t) => {
  const root = mkdtempSync(join(tmpdir(), "mazimi-map-"));
  const run = runFor(["detail"]);
  const dir = join(root, "runs", run.id);
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const job of run.jobs) {
    const sub = join(dir, job.key);
    mkdirSync(sub, { recursive: true });
    for (const frame of job.frames) {
      delete frame.view;
      frame.action = { kind: "inspect" };
      const bytes = job.key === "start" ? "home" : frame.nn === "004" ? "002" : frame.nn;
      writeFileSync(join(sub, frame.nn + ".png"), bytes);
    }
  }
  writeFileSync(join(dir, "run.json"), JSON.stringify(run));
  const q = new RunQueue({ root });
  const detail = q.detail(run.id, "person2");
  assert.deepEqual(
    detail.jobs[0].frames.map((f) => f.view),
    ["001", "001"],
  );
  assert.deepEqual(
    detail.jobs[1].frames.map((f) => f.view),
    ["001", "002", "003", "002"],
  );
  assert.equal(detail.mine, false);
  assert.doesNotMatch(JSON.stringify(detail), /action|fingerprint|person1/);
  assert.equal(q.list("person2").runs[0].jobs, undefined);
  q.close();
});
