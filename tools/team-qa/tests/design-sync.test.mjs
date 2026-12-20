import test from "node:test";
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { createDesignSync } from "../design-sync.mjs";
import { randomSecret } from "../access.mjs";

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), "mazimi-sync-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const bridge = randomSecret();
  let time = 10;
  const id = randomUUID();
  const record = { id, status: "passed", width: 390, jobs: [{ key: "detail", frames: [{ nn: "002" }] }] };
  const queue = {
    get(run) {
      assert.equal(run, id);
      return record;
    },
    folder() {
      return root;
    },
  };
  const make = () => createDesignSync({ root, queue, bridge, now: () => time });
  const service = make(),
    internal = (action, data = {}) => service.internal(action, data, bridge);
  const selected = { run: id, key: "detail", nn: "002" };
  return {
    root,
    bridge,
    record,
    make,
    service,
    internal,
    selected,
    tick(n) {
      time += n;
    },
  };
}
const changes = (id, revision) => ({
  id,
  revision,
  state: "draft",
  surface: "interest",
  title: "교통비 지원",
  caption: "답변하기",
  art: "policy",
  questions: [
    {
      text: "어떻게 이동하세요?",
      options: ["지하철", "버스", "자전거", "도보"],
      next: [null, null, null, null],
      private: "hidden",
    },
  ],
  name: "hidden",
  responses: ["hidden"],
  program_id: randomUUID(),
});

test("공유 초대만으로는 피그마 내용을 읽거나 수정할 수 없다", (t) => {
  const { service, internal } = fixture(t);
  for (const action of ["campaign", "ticket", "next", "ack", "failed", "status"]) {
    assert.throws(() => service.internal(action, {}, randomSecret()), { status: 403 });
    assert.throws(() => service.external(action, {}), { status: 403 });
  }
  assert.throws(() => internal("campaign", { ...changes(randomUUID(), 1), questions: [] }), {
    status: 400,
  });
  assert.throws(
    () => internal("campaign", { ...changes(randomUUID(), 1), art: "https://invalid.example/" }),
    { status: 400 },
  );
  assert.equal(internal("status").pending, 0);
});

test("같은 배너의 최신 수정만 전송하고 개인정보와 내부 이름을 제외한다", (t) => {
  const { bridge, make, internal, tick } = fixture(t);
  const id = randomUUID();
  assert.equal(internal("status").live, false);
  internal("campaign", changes(id, 1));
  const { item: old } = internal("next");
  assert.equal(internal("status").live, true);
  internal("campaign", changes(id, 3));
  internal("campaign", changes(id, 2));
  internal("ack", { ref: old.ref, node: "1:6" });
  const { item } = internal("next");
  assert.equal(item.revision, 3);
  assert.equal(internal("status").pending, 1);
  assert(!/hidden|program_id|responses|private/.test(JSON.stringify(item)));
  internal("failed", { ref: item.ref });
  assert.equal(internal("status").failed, true);
  assert.equal(internal("next").item, null);
  tick(10000);
  const reopened = make();
  assert.deepEqual(reopened.internal("next", {}, bridge).item, item);
  reopened.internal("campaign", { id, state: "discarded", revision: 4, title: "hidden" }, bridge);
  const end = reopened.internal("next", {}, bridge).item;
  assert.deepEqual(Object.keys(end).sort(), ["id", "kind", "ref", "revision", "state"]);
  reopened.internal("ack", { ref: end.ref, node: "346:1420" }, bridge);
  reopened.internal("campaign", changes(id, 3), bridge);
  assert.equal(reopened.internal("next", {}, bridge).item, null);
  tick(91000);
  assert.deepEqual(reopened.internal("status", {}, bridge), {
    pending: 0,
    live: false,
    failed: false,
    node: "346:1420",
  });
});

test("재검사 전송은 선택한 기록, 화면, 크기와 유효기간으로 제한된다", (t) => {
  const { service, record, root, internal, selected, tick } = fixture(t);
  const png = Buffer.from(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
    "base64",
  );
  mkdirSync(join(root, "detail"));
  writeFileSync(join(root, "detail", "002.png"), png);
  record.status = "running";
  assert.throws(() => internal("ticket", selected), { status: 400 });
  record.status = "passed";
  const grant = internal("ticket", selected);
  const upload = (d) =>
    service.external("preview", { ...selected, ticket: grant.ticket, image: png.toString("base64"), ...d });
  for (const d of [{ run: randomUUID() }, { nn: "003" }, { key: "search" }, { ticket: randomSecret() }])
    assert.throws(() => upload(d), { status: 403 });
  const wrong = Buffer.from(png);
  wrong.writeUInt32BE(2, 16);
  assert.throws(() => upload({ image: wrong.toString("base64") }), { status: 400 });
  assert.throws(() => upload({ image: "invalid" }), { status: 400 });
  assert.deepEqual(upload({}), { queued: true });
  const { item } = internal("next");
  assert.equal(item.kind, "preview");
  assert.equal(item.before, item.after);
  assert(!JSON.stringify(item).includes(grant.ticket));
  assert(!JSON.stringify(item).includes(record.id));
  tick(3600000);
  assert.throws(() => upload({}), { status: 403 });
});
