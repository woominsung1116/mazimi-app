import assert from "node:assert/strict";
import test from "node:test";
import { CheckError, show } from "../scenarios.mjs";

const detached = new Error("locator.scrollIntoViewIfNeeded: Element is not attached to the DOM");

test("제목을 그리던 중 요소가 교체되면 새 요소가 보이는지 다시 확인한다", async () => {
  const seen = [];
  const title = {
    async waitFor({ state }) {
      seen.push(state);
    },
    async scrollIntoViewIfNeeded() {
      seen.push("scroll");
      if (seen.length === 2) throw detached;
    },
  };
  await show(title, "공고 제목");
  assert.deepEqual(seen, ["visible", "scroll", "visible", "scroll"]);
});

test("실제 누락을 통과시키거나 교체된 항목을 계속 재시도하지 않는다", async () => {
  for (const [error, expected] of [
    [new Error("Timeout exceeded"), 1],
    [detached, 2],
  ]) {
    let calls = 0;
    const title = {
      async waitFor() {
        calls++;
      },
      async scrollIntoViewIfNeeded() {
        throw error;
      },
    };
    await assert.rejects(
      show(title, "공고 제목"),
      (err) => err instanceof CheckError && err.message.includes("공고 제목"),
    );
    assert.equal(calls, expected);
  }
});
