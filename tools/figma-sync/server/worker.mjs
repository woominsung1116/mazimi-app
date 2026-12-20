import { readFileSync } from "node:fs";
import { setTimeout as delay } from "node:timers/promises";
import { CanvasClient } from "./client.mjs";
import { deliver, inbox, placements } from "./sync.mjs";

const board = inbox(readFileSync("/run/mazimi-team/bridge", "utf8").trim());
const store = placements("/data/placements.json");
let stopped = false,
  client = null,
  retry = 0;
for (const signal of ["SIGINT", "SIGTERM"])
  process.once(signal, () => {
    stopped = true;
  });

// Only one consumer, only one outstanding canvas change. No model runs. No
// Figma polling on idle: the short poll below only visits the private queue.
try {
  while (!stopped) {
    let phase = "connection",
      item;
    try {
      if (!client || client.closed) {
        client = new CanvasClient();
        await client.start();
        console.log("Design connection ready");
      }
      phase = "board";
      ({ item } = await board("next"));
      retry = 0;
      if (!item) {
        await delay(3000);
        continue;
      }
      phase = "placement";
      const node = await deliver({ client, store, item });
      phase = "confirmation";
      await board("ack", { ref: item.ref, node });
      console.log("Preview updated");
    } catch {
      // Never log RPC errors, payloads, single-use URLs or browser data.
      console.error("Preview deferred during " + phase);
      if (item?.ref && phase === "placement") await board("failed", { ref: item.ref }).catch(() => {});
      if (phase === "connection" || phase === "placement") {
        client?.close();
        client = null;
      }
      retry = Math.min(retry + 1, 6);
      await delay(Math.min(60000, 2000 * 2 ** retry));
    }
  }
} finally {
  client?.close();
}
