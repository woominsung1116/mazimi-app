const $ = (id) => document.getElementById(id);
const hide = (id, hidden = true) => ($(id).hidden = hidden);
const set = (id, text) => ($(id).textContent = text);
const args = new URLSearchParams(location.hash.slice(1));
history.replaceState(null, "", location.pathname);
if (/^[\w-]{43}$/.test(args.get("connect"))) localStorage.setItem("editor-session", args.get("connect"));
const token = localStorage.getItem("editor-session") || "";
let current, change, proof, job, remote;
const github = "https://github.com/woominsung1116/mazimi-app";
function feedback(text) {
  hide("problem", !text);
  set("problem", text);
}
async function send(path, data) {
  const res = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json", "X-Mazimi-Editor": token },
    credentials: "omit",
    redirect: "error",
    body: JSON.stringify(data),
  });
  const value = await res.json();
  if (!res.ok) throw Object.assign(new Error(value.error), { status: res.status });
  return value;
}
async function work(path, title, params, success) {
  if (job) return;
  job = crypto.randomUUID();
  feedback("");
  hide("pending", false);
  set("task", title);
  hide("cancel", path === "/publish");
  for (const el of document.querySelectorAll(
    "#request button,#request textarea,#request input,#provider,#review button",
  ))
    el.disabled = true;
  try {
    const result = await send(path, { ...params, nonce: current.nonce, draft: change?.id, request: job });
    success(result);
  } catch (error) {
    feedback(error instanceof TypeError ? "수정 도구가 실행 중인지 확인해 주세요." : error.message);
  } finally {
    for (const el of document.querySelectorAll(
      "#request button,#request textarea,#request input,#provider,#review button",
    ))
      el.disabled = false;
    job = null;
    hide("pending");
  }
}
function mode() {
  const direct = $("provider").value === "direct";
  hide("natural", direct);
  hide("direct", !direct);
  $("instruction").required = !direct;
  $("old").required = direct;
  $("replacement").required = direct;
}
async function open() {
  try {
    if (!token)
      throw new Error(
        "먼저 이 PC에서 마지미 수정 도구를 실행해 주세요. 마지미 저장소의 tools/team-qa 폴더에서 npm run edit을 실행한 뒤, 테스트한 화면에서 다시 열어 주세요.",
      );
    current = await send("/open", {
      id: args.get("run"),
      key: args.get("key"),
      nn: args.get("frame"),
      ticket: args.get("ticket"),
    });
    const { screen, connection, team, tools } = current;
    remote = connection;
    set("section", screen.label);
    set("name", screen.step);
    $("before").src = screen.before;
    $("back").href = team + "/";
    set(
      "repo",
      remote?.write ? "GitHub 연결됨 ↗" : remote ? "GitHub 읽기 전용 ↗" : "GitHub 연결 필요 ↗",
    );
    if (!remote?.write) $("repo").classList.add("unavailable");
    if (!remote) feedback("터미널에서 gh auth login을 마치고 선택한 화면을 다시 열어 주세요.");
    for (const option of $("provider").options)
      if (option.value !== "direct") option.disabled = !tools[option.value];
    $("provider").value = tools.codex ? "codex" : tools.claude ? "claude" : "direct";
    $("instruction").value = (args.get("text") || "").slice(0, 500);
    mode();
    hide("notice");
    hide("session", false);
  } catch (e) {
    set("notice", e instanceof TypeError ? "수정 도구가 연결되지 않았어요." : e.message);
    set("repo", "GitHub ↗");
  }
}
$("provider").onchange = mode;
$("request").onsubmit = (e) => {
  e.preventDefault();
  const provider = $("provider").value;
  const params =
    provider === "direct"
      ? { provider, before: $("old").value, after: $("replacement").value }
      : { provider, phrase: $("instruction").value.trim() };
  work("/propose", "관련 코드를 확인하고 있어요…", params, (result) => {
    change = result;
    proof = null;
    set("summary", result.title);
    const patch = $("patch");
    patch.replaceChildren();
    for (const c of result.changes) {
      const box = document.createElement("details"),
        info = document.createElement("summary");
      info.textContent = c.path + " · " + c.line + "행";
      box.append(info);
      box.open = result.changes.length === 1;
      for (const [cls, content] of [
        ["del", "− " + c.before],
        ["add", "+ " + c.after],
      ]) {
        const pre = document.createElement("pre");
        pre.className = cls;
        pre.textContent = content;
        box.append(pre);
      }
      patch.append(box);
    }
    hide("request");
    hide("review", false);
    hide("test", false);
    for (const id of ["right", "report", "send", "published"]) hide(id);
  });
};
$("cancel").onclick = async () => {
  if (!job) return;
  try {
    await send("/stop", { request: job });
  } catch (e) {
    feedback(e.message);
  }
};
$("again").onclick = () => {
  change = null;
  proof = null;
  hide("review");
  hide("right");
  hide("request", false);
  hide("policy", false);
  feedback("");
  $("provider").focus();
};
$("test").onclick = () => {
  proof = null;
  hide("send");
  hide("report");
  hide("test");
  hide("right");
  work(
    "/check",
    "앱을 다시 빌드하고 같은 화면을 검사하고 있어요. 처음에는 몇 분 걸릴 수 있어요.",
    {},
    (result) => {
      if (result.after) {
        $("after").src = result.after;
        hide("right", false);
      }
      const passed = result.status === "passed" && !!result.proof;
      $("report").classList.toggle("warn", !passed);
      if (passed) {
        proof = result.proof;
        set(
          "report",
          result.design === "queued"
            ? "재검사 완료 · 피그마에 보냈어요."
            : result.design === "unavailable"
              ? "재검사 완료 · 피그마에 보내지 못했어요. 관리자에서 화면을 다시 열어 주세요."
              : "재검사 완료",
        );
        if (remote?.write) hide("send", false);
        else feedback("검토 요청을 보내려면 GitHub 쓰기 권한이 필요해요.");
      } else {
        set(
          "report",
          (result.reason || "한 번 더 확인해 주세요.") + (result.at ? " (" + result.at + ")" : ""),
        );
        hide("test", false);
      }
      hide("report", false);
    },
  ).finally(() => {
    if (!proof) hide("test", false);
  });
};
$("send").onclick = () => {
  const n = new Set(change.changes.map((c) => c.path)).size;
  set(
    "confirmBody",
    remote.repo +
      "에 파일 " +
      n +
      "개의 변경 사항을 올립니다. " +
      (remote.isPublic ? "공개 저장소라 누구나 코드를 볼 수 있어요. " : "") +
      "기준 버전은 " +
      change.revision +
      "입니다.",
  );
  $("confirm").showModal();
};
$("decline").onclick = () => $("confirm").close();
$("accept").onclick = () => {
  $("confirm").close();
  work("/publish", "GitHub에서 검토 요청을 만들고 있어요.", { proof, confirm: true }, (result) => {
    if (!result.url.startsWith(github + "/pull/")) throw new Error("검토 요청 주소를 확인해 주세요.");
    $("published").href = result.url;
    hide("send");
    hide("published", false);
    hide("policy");
    set("report", "새 브랜치에 검토 요청을 올렸어요. main 반영은 검토 후에 진행하세요.");
  });
};
for (const button of document.querySelectorAll(".phone")) {
  button.onclick = () => {
    $("large").src = button.querySelector("img").src;
    $("zoom").showModal();
  };
}
$("close").onclick = () => $("zoom").close();
async function openLogin(provider) {
  const label = provider === "codex" ? "ChatGPT · Codex" : "Claude Code";
  const site = provider === "codex" ? "https://chatgpt.com/auth/login" : "https://claude.ai/login";
  if (!token) {
    location.replace(site);
    return;
  }
  hide("repo");
  document.title = label + " 로그인";
  document.querySelector(".logo strong").textContent = label;
  set("notice", "공식 로그인 창에서 계속해 주세요.");
  try {
    await send("/ai-login", { provider, intent: args.get("intent"), request: crypto.randomUUID() });
    set("notice", "이 PC에서 " + label + " 로그인을 마쳤어요. 이 창을 닫고 팀 테스트로 돌아가세요.");
  } catch (e) {
    if (e.status === 403) location.replace(site);
    else set("notice", e instanceof TypeError ? "마지미 수정 도구를 다시 열어 주세요." : e.message);
  }
}
if (["codex", "claude"].includes(args.get("login"))) openLogin(args.get("login"));
else open();
