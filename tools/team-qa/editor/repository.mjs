import { spawn, execFileSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { root } from "./prepare.mjs";
import { validFiles, scope } from "./scope.mjs";
import { cases } from "../catalog.mjs";

export const repo = "woominsung1116/mazimi-app";
export const repoUrl = "https://github.com/" + repo;
const sha = /^[a-f0-9]{40}$/;
export class Problem extends Error {}
export function check(value, message = "변경할 화면과 내용을 확인해 주세요.") {
  if (!value) throw new Problem(message);
}
export function task(
  command,
  args,
  { cwd = root, timeout = 18000, input = "", max = 3 * 1024 * 1024, signal, interactiveLogin = false } = {},
) {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(new Problem("요청이 중지됐어요."));
    const env = {
      ...process.env,
      GIT_TERMINAL_PROMPT: "0",
      GH_PROMPT_DISABLED: "1",
      GH_NO_UPDATE_NOTIFIER: "1",
    };
    // Keep tokens for the owning CLI only. Docker builds and previews receive none.
    for (const k of Object.keys(env)) {
      if (/^(?:GH_|GITHUB_)/.test(k) && command !== "gh") delete env[k];
      if (/^(?:OPENAI_|CODEX_API_KEY)/.test(k) && command !== "codex") delete env[k];
      if (/^(?:ANTHROPIC_|CLAUDE_CODE_OAUTH_TOKEN)/.test(k) && command !== "claude") delete env[k];
      if (/^(?:QA_|MAT_ROOT|DATABASE_URL|SUPABASE_|EXPO_TOKEN)/.test(k)) delete env[k];
    }
    if (interactiveLogin) {
      for (const key of [
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
      ])
        delete env[key];
    }
    if (command === "gh") env.GH_HOST = "github.com";
    const child = spawn(command, args, {
      cwd,
      stdio: ["pipe", interactiveLogin ? "ignore" : "pipe", "ignore"],
      timeout,
      signal,
      env,
      windowsHide: true,
    });
    const chunks = [];
    let bytes = 0;
    child.stdout?.on("data", (data) => {
      bytes += data.length;
      if (bytes <= max) chunks.push(data);
      else child.kill();
    });
    child.stdin.on("error", () => {});
    child.on("error", reject);
    child.once("close", (code) => {
      if (code === 0 && bytes <= max) resolve(Buffer.concat(chunks).toString("utf8"));
      else reject(new Error("Command unavailable"));
    });
    child.stdin.end(input);
  });
}
export async function github(path, body) {
  const args = ["api", "--hostname", "github.com", "repos/" + repo + (path ? "/" + path : "")];
  if (body !== undefined) args.push("--method", "POST", "--input", "-");
  try {
    return JSON.parse(await task("gh", args, { input: body === undefined ? "" : JSON.stringify(body) }));
  } catch {
    throw new Problem(
      "GitHub 연결 또는 권한을 확인해 주세요. 내 PC에서 gh auth login으로 연결할 수 있어요.",
    );
  }
}
export async function head(api = github) {
  const info = await api("branches/main");
  const commit = info.commit?.sha,
    tree = info.commit?.commit?.tree?.sha;
  check(
    sha.test(commit) && sha.test(tree) && info.name === "main",
    "GitHub에서 기준 버전을 확인하지 못했어요.",
  );
  return { commit, tree };
}
export async function checkout(key, api = github) {
  check(Object.hasOwn(scope, key));
  const base = await head(api);
  const read = (format) =>
    execFileSync("git", ["show", format], { cwd: root, encoding: "utf8", timeout: 5000 });
  try {
    const tree = () =>
      execFileSync("git", ["rev-parse", "--verify", base.commit + ":apps/mobile"], {
        cwd: root,
        encoding: "utf8",
        stdio: ["ignore", "pipe", "ignore"],
        timeout: 6000,
      }).trim();
    try {
      base.mobile = tree();
    } catch {
      await task(
        "git",
        ["fetch", "--no-tags", "--no-write-fetch-head", repoUrl + ".git", "refs/heads/main"],
        { timeout: 70000 },
      );
      base.mobile = tree();
    }
    check(sha.test(base.mobile));
    const content = Object.fromEntries(scope[key].map((path) => [path, read(base.mobile + ":" + path)]));
    return { base, content };
  } catch {
    throw new Problem("마지미 main의 모바일 소스를 불러오지 못했어요. 저장소와 네트워크를 확인해 주세요.");
  }
}
export async function connection(api = github) {
  const r = await api("");
  check(
    r.full_name?.toLowerCase() === repo && r.default_branch === "main",
    "마지미 저장소가 맞는지 확인해 주세요.",
  );
  return { repo, url: repoUrl, write: r.permissions?.push === true, isPublic: r.private === false };
}

// Use GitHub's Git data API. Never stage, commit or push a local working tree.
// A partial API failure may be retried on the same branch and draft.
export async function publish(draft, proof, api = github) {
  check(
    draft.status === "passed" && draft.proof === proof && proof && validFiles(draft.key, draft.files),
    "통과한 수정안을 먼저 확인해 주세요.",
  );
  const { key, files, base } = draft;
  if (draft.pull) return draft.pull;
  const remote = await connection(api);
  check(remote.write, "GitHub에 쓰기 권한이 있는 계정으로 연결해 주세요.");
  const current = await head(api);
  check(
    current.commit === base.commit && current.tree === base.tree,
    "그동안 main이 바뀌었어요. 최신 버전으로 다시 확인해 주세요.",
  );
  const title = "모바일 " + cases[key].label + " 화면 수정";
  draft.branch ??= "qa/" + key + "-" + randomBytes(6).toString("hex");
  check(new RegExp("^qa/" + key + "-[0-9a-f]{12}$").test(draft.branch));
  if (!draft.publishedCommit) {
    const tree = await api("git/trees", {
      base_tree: base.tree,
      tree: files.map(({ path, content }) => ({
        path: "apps/mobile/" + path,
        type: "blob",
        mode: "100644",
        content,
      })),
    });
    check(sha.test(tree.sha) && tree.sha !== base.tree, "변경된 파일이 없어요.");
    const commit = await api("git/commits", { message: title, tree: tree.sha, parents: [base.commit] });
    check(sha.test(commit.sha));
    draft.publishedCommit = commit.sha;
  }
  if (!draft.pushed) {
    try {
      const r = await api("git/refs", { ref: "refs/heads/" + draft.branch, sha: draft.publishedCommit });
      check(r.ref === "refs/heads/" + draft.branch && r.object?.sha === draft.publishedCommit);
    } catch {
      const r = await api("git/ref/heads/" + draft.branch);
      check(r.object?.sha === draft.publishedCommit, "새 검토용 브랜치를 만들지 못했어요.");
    }
    draft.pushed = true;
  }
  const existing = await api(
    "pulls?state=open&base=main&head=" + encodeURIComponent(repo.split("/")[0] + ":" + draft.branch),
  );
  check(Array.isArray(existing));
  const item =
    existing[0] ??
    (await api("pulls", {
      base: "main",
      head: draft.branch,
      title,
      draft: true,
      body: `마지미 모바일 웹에서 **${cases[key].label}** 항목을 수정했습니다.\n\n- 화면 너비 ${draft.width}px\n- 타입 검사와 앱 빌드 통과\n- 예시 데이터를 사용한 화면 검사 ${draft.steps}단계 통과\n\n변경된 파일과 GitHub 검사 결과를 확인해 주세요.`,
    }));
  check(Number.isInteger(item.number) && item.number > 0);
  draft.pull = repoUrl + "/pull/" + item.number;
  return draft.pull;
}
