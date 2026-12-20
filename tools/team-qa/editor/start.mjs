// Local browser pairing is separate from the shareable team link.
import { randomBytes } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync, renameSync } from "node:fs";
import { execFile } from "node:child_process";
import { fileURLToPath } from "node:url";
import { once } from "node:events";
import { connect, config } from "../mcp.mjs";
import { createEditor } from "./service.mjs";
import { teamOrigin } from "../access.mjs";
import { check, Problem } from "./repository.mjs";

process.umask(0o077);
const state = fileURLToPath(new URL("../.state/", import.meta.url));
const alternate = process.argv.includes("--alternate");
const port = alternate ? 8792 : 8791;
const entry = state + (alternate ? "editor-alternate.html" : "editor-start.html");
async function getClient() {
  const arg = process.argv.indexOf("--invite-file");
  if (arg >= 0) {
    const link = readFileSync(process.argv[arg + 1], "utf8").trim();
    const u = new URL(link);
    check(teamOrigin(u.origin) && /^#[\w-]{43}$/.test(u.hash) && link === u.origin + "/" + u.hash);
    return { origin: u.origin, code: u.hash.slice(1), id: randomBytes(18).toString("base64url") };
  }
  try {
    return config();
  } catch {
    await connect();
    return config();
  }
}
function openLocal() {
  const [cmd, args] =
    process.platform === "darwin"
      ? ["open", [entry]]
      : process.platform === "win32"
        ? ["explorer.exe", [entry]]
        : ["xdg-open", [entry]];
  execFile(cmd, args, (e) => {
    if (e) console.error("해당 컴퓨터에서 위 파일을 열어 주세요.");
  });
}
async function start() {
  const client = await getClient();
  const editor = createEditor({ client, port });
  mkdirSync(state, { recursive: true, mode: 0o700 });
  editor.server.listen(port, "127.0.0.1");
  try {
    await once(editor.server, "listening");
  } catch (e) {
    if (e.code === "EADDRINUSE")
      throw new Problem(port + " 포트를 이미 사용하고 있어요. 열어 둔 수정 도구를 확인해 주세요.");
    throw e;
  }
  try {
    const tmp = entry + "." + randomBytes(5).toString("hex");
    writeFileSync(
      tmp,
      `<!doctype html><html lang="ko"><meta charset="utf-8"><meta name="referrer" content="no-referrer"><title>마지미 화면 수정</title><meta http-equiv="refresh" content="0;url=${editor.link}"><a href="${editor.link}" rel="noreferrer">내 컴퓨터에서 수정 도구 열기</a></html>`,
      { mode: 0o600, flag: "wx" },
    );
    renameSync(tmp, entry);
    console.log("마지미 수정 도구가 이 컴퓨터에 연결됐어요. 이 파일은 공유하지 마세요.\n" + entry);
    if (process.argv.includes("--open")) openLocal();
  } catch (e) {
    editor.close();
    throw e;
  }
  for (const sig of ["SIGTERM", "SIGINT"]) process.once(sig, editor.close);
}
start().catch((e) => {
  console.error(
    e instanceof Problem
      ? e.message
      : "마지미 수정 도구를 시작하지 못했어요. 초대 링크와 권한을 확인해 주세요.",
  );
  process.exitCode = 1;
});
