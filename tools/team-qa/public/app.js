import { requestPlan, ids, roles } from "./catalog.mjs";
import { setupMap } from "./map.mjs";
import { adminBase, imageURL } from "./flow.mjs";
const $ = (id) => document.getElementById(id);
const set = (id, txt) => {
  $(id).textContent = txt;
};
const hidden = (id, v = true) => {
  $(id).hidden = v;
};
const element = (tag, txt, cls) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  n.textContent = txt;
  return n;
};
const dateFormat = new Intl.DateTimeFormat("ko-KR", {
  month: "numeric",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
  timeZone: "Asia/Seoul",
});
const statusText = {
  passed: "완료",
  failed: "확인 필요",
  queued: "대기 중",
  running: "진행 중",
  review: "기록 확인 중",
  blocked: "보류",
  waiting: "대기",
  cancelled: "중지됨",
};
const live = (r) => !!r && ["queued", "running", "review"].includes(r.status);
const examples = [
  ["전체 검사", ids],
  ["검색", ["search", "related"]],
  ["내 지역", ["local"]],
  ["조건", ["detail"]],
  ["즐겨찾기", ["brand", "guest"]],
  ["설문", ["survey", "branch", "popup"]],
  ["비서", ["assistant"]],
];
let current = null,
  detail = null,
  index = -1,
  state = { runs: [] },
  sending = false,
  watch = null;
let pinned = false,
  version = 0,
  followKey = null,
  historyValue = "",
  frames = [];
const flow = setupMap(pick, renderPosition);
const embedded = !!adminBase;
document.body.classList.toggle("embedded", embedded);
for (const link of document.querySelectorAll(".adminLink"))
  link.hidden = embedded || location.hostname !== "mazimi-qa.tail874359.ts.net";
let teamKey = embedded ? "" : location.hash.slice(1);
if (location.hash || location.search) history.replaceState(null, "", location.pathname);
async function request(path, body, signal) {
  const options = { credentials: "same-origin", cache: "no-store", signal };
  if (body)
    Object.assign(options, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
  if (embedded) options.headers = { ...options.headers, "x-mazimi-csrf": "1" };
  const r = await fetch(adminBase + path, options);
  let data;
  try {
    data = await r.json();
  } catch {
    throw new Error("서버에 다시 연결해 주세요.");
  }
  if (!r.ok) throw Object.assign(new Error(data.error), { status: r.status });
  return data;
}
function message(text = "") {
  hidden("note", !text);
  set("note", text);
}
function locked() {
  if (embedded && window.parent !== window) window.parent.postMessage("mazimi-qa-session", location.origin);
  for (const id of ["enlarged", "modify", "wideMap"]) if ($(id).open) $(id).close();
  hidden("share");
  hidden("historyControl");
  hidden("options");
  hidden("board");
  hidden("entry", false);
  hidden("connection");
}
function toggleBusy() {
  const blocked = sending || state.runs.some((r) => r.mine && live(r));
  for (const b of document.querySelectorAll("#start,#examples button,#size,#repeat")) b.disabled = blocked;
  $("cancel").disabled = sending;
}
async function submit(path, body = {}) {
  if (sending) return;
  sending = true;
  toggleBusy();
  message();
  try {
    const result = await request(path, body);
    if (result.id) {
      current = result.id;
      pinned = false;
      followKey = null;
      index = -1;
      detail = null;
      $("phrase").value = "";
      updateIntent();
      state.runs = [result, ...state.runs.filter((r) => r.id !== result.id)];
    }
    watch?.abort();
    await refresh();
  } catch (e) {
    if (e.status === 401) locked();
    else message(e.status ? e.message : "연결을 확인하고 다시 시도해 주세요.");
  } finally {
    sending = false;
    toggleBusy();
  }
}
function start(selected) {
  if (!selected.length) {
    message("‘검색 필터를 확인해 줘’처럼 적거나 빠른 검사를 선택해 주세요.");
    return;
  }
  submit("/api/runs", { selected, width: Number($("size").value) });
}
for (const [label, selected] of examples) {
  const button = element("button", label);
  button.onclick = () => {
    $("quick").open = false;
    start(selected);
  };
  $("examples").append(button);
}
$("ask").onsubmit = (e) => {
  e.preventDefault();
  if ($("start").disabled) return;
  const text = $("phrase").value.trim();
  if (!text) {
    $("phrase").focus();
    message("검사할 내용을 적거나 빠른 검사를 선택해 주세요.");
    return;
  }
  if (/실패|다시검사/.test(text) && detail?.status === "failed") return $("repeat").click();
  const plan = requestPlan(text);
  if (plan.selected) return start(plan.selected);
  if (!plan.query) {
    hidden("scope");
    message("개인정보나 링크를 빼고 80자 안으로 적어 주세요.");
    return;
  }
  submit("/api/runs", { query: plan.query, width: Number($("size").value) });
};
function updateIntent() {
  const text = $("phrase").value.trim();
  const { selected } = requestPlan(text);
  set("start", selected ? "검사" : "검색");
  set("scope", selected
    ? "예시 데이터로 화면을 검사해요."
    : "검색어와 화면은 팀에 공유돼요. 개인정보는 빼주세요.");
  hidden("scope", !text);
}
$("phrase").oninput = () => { message(); updateIntent(); };
// Keep controls still when focus moves from the search field to a button.
for (const popup of document.querySelectorAll(".popup")) {
  document.addEventListener("pointerdown", (event) => {
    if (!popup.contains(event.target)) popup.open = false;
  });
  document.addEventListener("focusin", (event) => {
    if (!popup.contains(event.target)) popup.open = false;
  });
  popup.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && popup.open) {
      popup.open = false;
      popup.querySelector("summary").focus();
    }
  });
}
$("size").onchange = () => {
  $("options").open = false;
  $("phrase").focus();
};
$("history").onchange = () => {
  current = $("history").value;
  pinned = true;
  index = -1;
  followKey = null;
  message();
  watch?.abort();
  refresh().catch(() => message("기록을 불러오지 못했어요."));
};
$("cancel").onclick = () => submit("/api/runs/" + current + "/stop");
$("repeat").onclick = () => {
  if (!detail) return;
  if (detail.status === "failed") return submit("/api/runs/" + current + "/retry");
  if (detail.query) return submit("/api/runs", { query: detail.query, width: detail.width });
  return submit("/api/runs", { selected: detail.jobs.map((j) => j.key), width: detail.width });
};
let optionKey = "";
$("step").onchange = () => pick(Number($("step").value));
function renderPosition() {
  const range = flow.range();
  const count = range?.count ?? frames.length;
  const at = index - (range?.first ?? 0);
  $("prev").disabled = at <= 0;
  $("next").disabled = at < 0 || at >= count - 1;
  const chooser = $("step");
  const first = range?.first ?? 0;
  const key = [detail?.id, count, first].join("/");
  if (optionKey !== key) {
    optionKey = key;
    chooser.replaceChildren();
    for (let i = first; i < first + count; i++) {
      const frame = frames[i];
      chooser.append(new Option(i - first + 1 + ". " + frame.label, String(i)));
    }
  }
  chooser.value = String(index);
  chooser.disabled = count < 2;
  chooser.parentElement.title = frames[index]?.label || "";
  hidden("step", count < 2);
  $("step").closest(".scrub").hidden = count < 2;
  set("where", at < 0 ? "" : at + 1 + " / " + count);
}
$("prev").onclick = () => pick(index - 1);
$("next").onclick = () => pick(index + 1);
$("zoom").onclick = () => {
  if (!frames[index]) return;
  $("largeFrame").src = $("frame").src;
  $("largeFrame").alt = $("frame").alt;
  $("enlarged").showModal();
};
$("shrink").onclick = () => $("enlarged").close();
$("enlarged").onclick = (e) => {
  if (e.target === $("enlarged")) $("enlarged").close();
};
$("enlarged").onkeydown = (e) => {
  if (e.key === "ArrowLeft") $("prev").click();
  if (e.key === "ArrowRight") $("next").click();
};
$("follow").onclick = () => {
  flow.followLatest();
  followKey = null;
  index = -1;
  renderFrames();
};

// An admin may also pass a short-lived grant to return a rechecked
// screenshot for this step. No invitation, session or Figma key leaves here.
// The local tool requires a separately paired browser and explicit confirmation.
let editTarget;
$("edit").onclick = () => {
  const frame = frames[index];
  if (!frame || !detail || live(detail) || detail.query) return;
  editTarget = { run: detail.id, key: frame.job.key, frame: frame.nn };
  set("editStep", frame.job.label + " · " + frame.nn.replace(/^0+/, "") + "단계");
  set("editNote", "내 컴퓨터에서 수정 전후를 비교하고 GitHub에 검토를 요청할 수 있어요.");
  $("idea").value = "";
  $("setup").open = false;
  $("continue").href = localEditor + "/#" + new URLSearchParams(editTarget);
  $("modify").showModal();
  $("idea").focus();
  if (embedded) {
    const target = editTarget;
    const link = $("continue");
    link.removeAttribute("href");
    link.setAttribute("aria-disabled", "true");
    void request(
      "/figma/ticket",
      { run: target.run, key: target.key, nn: target.frame },
      AbortSignal.timeout(4000),
    )
      .then(({ ticket }) => {
        if (editTarget !== target || !ticket) return;
        target.ticket = ticket;
        set("editNote", "검사를 통과한 수정 전후 화면은 피그마에도 반영돼요.");
      })
      .catch(() => {
        if (editTarget === target)
          set("editNote", "피그마 연결을 확인하지 못했어요. 이 PC에서 수정은 계속할 수 있어요.");
      })
      .finally(() => {
        if (editTarget !== target) return;
        link.href = localEditor + "/#" + new URLSearchParams(target);
        link.removeAttribute("aria-disabled");
      });
  }
};
$("dismiss").onclick = () => $("modify").close();
$("continue").onclick = (e) => {
  if ($("continue").hasAttribute("aria-disabled")) {
    e.preventDefault();
    return;
  }
  const text = $("idea").value.trim();
  if (!editTarget || /https?:\/\/|비밀번호|주민번호|개인키|계좌번호|[A-Za-z0-9_-]{42,}/i.test(text)) {
    e.preventDefault();
    set("editNote", "링크나 계정 정보는 빼고 바꿀 내용만 적어 주세요.");
    return;
  }
  $("continue").href = localEditor + "/#" + new URLSearchParams({ ...editTarget, text });
  $("modify").close();
};
function pick(i) {
  if (!frames.length || i < 0 || i >= frames.length) return;
  followKey = frames[i].job.key;
  index = i;
  renderFrames();
}
function renderFrames() {
  const busy = live(detail);
  const active = detail.jobs.find((j) => j.status === "running");
  const failed = detail.jobs.find((j) => j.status === "failed");
  frames = detail.jobs.flatMap((job) => job.frames.map((f) => ({ ...f, job })));
  if (!followKey) {
    const bad = !busy && failed ? frames.findIndex((x) => x.job === failed && !x.success) : -1;
    index = bad >= 0 ? bad : frames.length - 1;
  }
  const frame = frames[index];
  hidden("frame", !frame);
  hidden("follow", !(busy && followKey));
  hidden("edit", busy || !frame || !!detail.query);
  if (!frame) {
    if ($("enlarged").open) $("enlarged").close();
    set("where", "");
    set("hint", active?.label || "");
  } else {
    const file = imageURL(detail.id, frame.job.key, frame.nn);
    if ($("frame").getAttribute("src") !== file) $("frame").src = file;
    $("frame").alt = frame.label;
    if ($("enlarged").open) {
      $("largeFrame").src = file;
      $("largeFrame").alt = frame.label;
    }
    set("hint", detail.query ? frame.label : frame.job.label + " · 예시");
  }
  flow.update(detail, index, busy && !followKey);
  renderPosition();
  const selected = frame?.job.key;
  for (const el of $("checks").children)
    el.setAttribute("aria-current", String(el.dataset.key === selected));
}
function render() {
  hidden("work", !detail);
  if (!detail) {
    if ($("wideMap").open) $("wideMap").close();
    return;
  }
  const active = live(detail);
  const issue = detail.jobs.find((j) => j.status === "failed");
  const empty = detail.checked === 0;
  hidden("lookupResult", !detail.query);
  if (detail.query) {
    set("searched", "실제 앱 검색 · " + detail.query);
    set("hits", Number.isSafeInteger(detail.hits) ? "검색 결과 " + detail.hits.toLocaleString("ko-KR") + "건" : "");
  }
  if (empty && $("wideMap").open) $("wideMap").close();
  hidden("results", empty);
  const issueText = issue ? issue.label + " · " + (issue.reason || "확인이 필요해요") : "";
  const showStatus = active || detail.status === "cancelled" || empty;
  hidden("overview", !showStatus && !issue);
  hidden("activity", !showStatus);
  let status = showStatus ? statusText[detail.status] : "";
  if (empty && detail.status === "running") status = "첫 화면을 여는 중";
  if (empty && issue) status = issueText;
  set("summary", status);
  $("summary").classList.toggle("problem", empty && !!issue);
  hidden("cancel", !active || !detail.mine);
  // An interrupted run can have no screenshots. Keep retry beside the status in that case.
  const actions = empty ? $("activity") : document.querySelector(".toolEnd");
  if ($("repeat").parentElement !== actions) actions.append($("repeat"));
  hidden("repeat", active);
  const repeat = !empty && detail.status === "failed" ? "실패한 항목만 다시" : "다시 검사";
  $("repeat").title = repeat;
  $("repeat").setAttribute("aria-label", repeat);
  $("repeat").querySelector("span").textContent = repeat;
  hidden("checkIssue", !issue || empty);
  if (issue && !empty) {
    set("checkIssue", issueText + "  ›");
    $("checkIssue").onclick = () => {
      $("showList").click();
      const item = $("checks").querySelector('[data-key="' + issue.key + '"]');
      const first = frames.findIndex((f) => f.job.key === issue.key && !f.success);
      if (first >= 0) pick(first);
      item?.scrollIntoView({ block: "nearest" });
    };
  }
  $("progress").hidden = !active || detail.status === "queued";
  $("progress").max = detail.total;
  $("progress").value = detail.checked;
  const checks = $("checks");
  const focus = checks.contains(document.activeElement) ? document.activeElement.dataset.key : null;
  checks.replaceChildren();
  for (const job of detail.jobs) {
    const btn = element("button", "", "check " + job.status);
    btn.dataset.key = job.key;
    btn.type = "button";
    btn.title = roles[job.role].duty;
    const symbol =
      job.status === "passed" ? "✓" : job.status === "failed" ? "!" : job.status === "running" ? "" : "·";
    const badge = element("span", symbol, "icon");
    badge.setAttribute("aria-hidden", "true");
    const state =
      job.status === "running"
        ? Math.min(job.total, job.frames.length + 1) + " / " + job.total
        : statusText[job.status];
    btn.append(badge, element("span", job.label, "testLabel"));
    if (job.status !== "passed") btn.append(element("small", state));
    else btn.setAttribute("aria-label", job.label + ", 검사 완료");
    if (job.reason && job.status === "failed") btn.append(element("em", job.reason));
    if (job.frames.length)
      btn.onclick = () => {
        pick(frames.findLastIndex((f) => f.job.key === job.key));
        if (matchMedia("(max-width:660px)").matches) $("viewer").scrollIntoView({ block: "start" });
      };
    else btn.disabled = true;
    checks.append(btn);
  }
  if (focus) checks.querySelector('[data-key="' + focus + '"]')?.focus({ preventScroll: true });
  renderFrames();
}
function updateList() {
  hidden("historyControl", state.runs.length < 2);
  hidden("options", false);
  const value = state.runs.map((r) => r.id + r.status).join();
  if (value !== historyValue) {
    $("history").replaceChildren();
    for (const r of state.runs) {
      const opt = element(
        "option",
        dateFormat.format(r.created) +
          " · " +
          r.title +
          (r.status === "passed" ? "" : " · " + statusText[r.status]),
      );
      opt.value = r.id;
      $("history").append(opt);
    }
    historyValue = value;
  }
  $("history").value = current || "";
}
async function refresh(snapshot) {
  const n = ++version;
  const status = snapshot || (await request("/api/state"));
  if (n !== version) return;
  state = status;
  const old = current;
  const own = state.runs.find((r) => r.mine && live(r));
  if (!pinned || !state.runs.some((r) => r.id === current)) {
    current = own?.id || status.current || state.runs[0]?.id || null;
  }
  if (current !== old) {
    followKey = null;
    index = -1;
    detail = null;
  }
  updateList();
  toggleBusy();
  const run = current ? await request("/api/runs/" + current) : null;
  if (n !== version) return;
  detail = run;
  render();
  hidden("connection");
  hidden("board", false);
}
function enableShare(code) {
  // The admin shares a plain sign-in URL. Only an invited tab can
  // re-share the original invitation. Neither is kept in local storage.
  const link = code ? location.origin + "/#" + code : "https://mazimi-qa.tail874359.ts.net/";
  if (embedded) {
    $("share").setAttribute("aria-label", "관리자 로그인 링크 복사");
    $("share").title = "관리자 로그인 링크 복사";
    set("copied", "관리자 로그인 링크를 복사했어요");
  }
  hidden("share", false);
  let notice;
  $("share").onclick = async () => {
    try {
      await navigator.clipboard.writeText(link);
      hidden("copied", false);
      clearTimeout(notice);
      notice = setTimeout(() => hidden("copied"), 2200);
    } catch {
      if (link) window.prompt("링크를 복사해 주세요.", link);
      else message("초대 링크를 확인하지 못했어요.");
    }
  };
}
async function main() {
  if (embedded) enableShare();
  if (teamKey) {
    try {
      await request("/session", { code: teamKey });
      enableShare(teamKey);
    } catch (e) {
      if (e.status === 403) {
        locked();
        return;
      }
    } finally {
      teamKey = null;
    }
  }
  while (true) {
    if (document.hidden)
      await new Promise((resolve) =>
        document.addEventListener("visibilitychange", resolve, { once: true }),
      );
    watch = new AbortController();
    try {
      const snapshot = await request(
        "/api/state" + (state.cursor ? "?after=" + state.cursor : ""),
        undefined,
        watch.signal,
      );
      if (snapshot.cursor !== state.cursor || (!detail && snapshot.runs.length) || !$("connection").hidden)
        await refresh(snapshot);
    } catch (e) {
      if (e.name === "AbortError") continue;
      if (e.status === 401 || e.status === 403) {
        locked();
        return;
      }
      state.cursor = null;
      hidden("connection", false);
      set("connection", "다시 연결하고 있어요…");
      await new Promise((resolve) => setTimeout(resolve, 3000));
    }
  }
}
document.addEventListener("visibilitychange", () => watch?.abort());
window.addEventListener("hashchange", () => {
  if (/^#[\w-]{43}$/.test(location.hash)) location.reload();
});
// The second loopback port is reserved for a separately paired update
// while an older editor is still open. Never follow a remote redirect.
const pcEditors = ["http://127.0.0.1:8791", "http://127.0.0.1:8792"];
let localEditor = pcEditors[0];
const aiNames = { codex: "ChatGPT · Codex", claude: "Claude Code" };
const aiButtons = { codex: $("loginChatGPT"), claude: $("loginClaude") };
const aiStates = {
  connected: "연결됨", signed_out: "CLI 로그인", install: "설치 필요",
  other: "CLI 로그인", unknown: "확인 필요", offline: "연결 안 됨", loading: "확인 중",
};
let checking, loginInProgress;
async function localRequest(path, origin = localEditor) {
  const r = await fetch(origin + path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
    credentials: "omit",
    redirect: "error",
    cache: "no-store",
    signal: AbortSignal.timeout(9500),
  });
  if (!r.ok) throw new Error("bridge");
  return r.json();
}
function paintAI(data, hint = "") {
  for (const [name, button] of Object.entries(aiButtons)) {
    const state = Object.hasOwn(aiStates, data[name]) ? data[name] : "unknown";
    button.dataset.state = state;
    button.disabled = ["offline", "loading", "install"].includes(state);
    set(name + "State", aiStates[state]);
    const label = aiNames[name] + " " + aiStates[state] + (state === "connected" ? " · 다시 로그인" : "");
    button.setAttribute("aria-label", label);
    button.title = label;
  }
  set("aiHelp", hint);
}
function unavailable() {
  localEditor = pcEditors[0];
  paintAI({ codex: "offline", claude: "offline" },
    "이 PC에서 tools/team-qa 폴더의 npm run edit을 실행하고 브라우저의 로컬 네트워크 접근을 허용해 주세요.");
}
async function checkAI() {
  if (!$("options").open || document.hidden || checking || loginInProgress) return;
  checking = true;
  $("checkAI").disabled = true;
  paintAI({ codex: "loading", claude: "loading" });
  try {
    let data;
    for (const origin of pcEditors) {
      const result = await localRequest("/ai-status", origin).catch(() => null);
      if (result && [result.codex, result.claude].every(s => Object.hasOwn(aiStates, s))) {
        localEditor = origin;
        data = result;
        break;
      }
    }
    if (!data) throw new Error("bridge");
    const states = [data.codex, data.claude];
    const hints = [];
    if (states.includes("other")) hints.push("개인 계정으로 CLI에 로그인해 주세요.");
    if (states.includes("install")) hints.push("사용할 CLI를 이 PC에 설치한 뒤 다시 확인해 주세요.");
    if (states.includes("unknown")) hints.push("로그인 상태를 확인하지 못했어요. 다시 로그인해 주세요.");
    paintAI(data, hints.join(" "));
  } catch {
    unavailable();
  } finally {
    checking = false;
    $("checkAI").disabled = false;
  }
}
async function personalLogin(provider) {
  if (loginInProgress || checking || aiButtons[provider].disabled) return;
  const popup = window.open("about:blank", "_blank");
  if (!popup) {
    set("aiHelp", "CLI 로그인 창을 열 수 있도록 팝업을 허용해 주세요.");
    return;
  }
  popup.opener = null;
  popup.document.title = aiNames[provider] + " 로그인";
  popup.document.body.textContent = "이 PC에서 CLI 로그인을 시작하고 있어요…";
  loginInProgress = true;
  try {
    const { intent } = await localRequest("/ai-intent/" + provider);
    if (!/^[\w-]{43}$/.test(intent)) throw new Error("unavailable");
    popup.location.replace(localEditor + "/#" + new URLSearchParams({ login: provider, intent }));
    set("aiHelp", "CLI 로그인을 마치고 이 창으로 돌아오세요.");
  } catch {
    popup.close();
    unavailable();
  } finally {
    loginInProgress = false;
  }
}
$("options").addEventListener("toggle", checkAI);
window.addEventListener("focus", checkAI);
document.addEventListener("visibilitychange", checkAI);
$("checkAI").onclick = checkAI;
for (const name of Object.keys(aiButtons)) aiButtons[name].onclick = () => personalLogin(name);
main();
