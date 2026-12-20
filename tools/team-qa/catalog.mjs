// Only a validated guest search enters the real app. Fixture actions receive fixed IDs.
// Each specialist owns its checks, gets a fresh session and returns evidence.
export const roles = {
  plan: { name: "진행", duty: "요청을 나누고 순서와 동시 실행 수를 조절해요." },
  start: { name: "시작", duty: "앱이 열리고 첫 화면이 보이는지 확인해요." },
  search: { name: "검색", duty: "입력, 추천 검색어와 결과 화면을 살펴봐요." },
  local: { name: "지역", duty: "선택한 구와 부산 전체 혜택을 함께 확인해요." },
  detail: { name: "혜택", duty: "자격 조건과 대안 혜택을 비교해요." },
  brand: { name: "브랜드", duty: "즐겨찾기와 브랜드별 목록을 확인해요." },
  guest: { name: "비회원", duty: "로그인이 필요한 기능이 보호되는지 확인해요." },
  survey: { name: "설문", duty: "한 문항, 이어지는 질문과 중복 응답을 확인해요." },
  assistant: { name: "비서", duty: "목적을 다시 묻고 고른 내용으로 찾는지 확인해요." },
  review: { name: "결과 확인", duty: "각 단계의 화면과 판정이 모두 남았는지 검토해요." },
};

const role = (owner, label, steps, needs = ["start"]) => ({ owner, label, steps, needs });
// Live search never participates in a fixture suite or a Figma/edit request.
export const lookup = role("search", "실제 앱 검색", [
  "마지미를 열어요",
  "로그인 없이 둘러봐요",
  "탐색으로 이동해요",
  "검색창을 열어요",
  "입력한 문장을 그대로 넣어요",
  "서버 응답과 앱 결과를 비교해요",
], []);

export const cases = {
  start: role("start", "홈 열기", ["홈이 열려요", "주요 메뉴를 사용할 수 있어요"], []),
  search: role("search", "검색 중 필터 숨김", [
    "검색 전에는 필터가 보여요",
    "입력창을 열면 필터가 사라져요",
    "추천 검색어가 보여요",
    "결과에도 필터가 없어요",
    "닫으면 필터가 돌아와요",
  ]),
  local: role("local", "부산 금정구 혜택", [
    "금정구와 부산 전체 혜택이 보여요",
    "다른 구의 전용 혜택은 빠져요",
    "검색할 때도 선택한 지역이 유지돼요",
  ]),
  related: role("search", "연관 혜택", [
    "토익 응시료를 검색해요",
    "검색 결과와 연관 혜택을 나눠 보여줘요",
    "결과가 없으면 다른 검색어를 제안해요",
  ]),
  detail: role("detail", "조건에 따른 대안", [
    "혜택 상세를 열어요",
    "맞지 않는 조건과 확인할 조건을 구분해요",
    "맞지 않는 혜택은 대안에서 빠져요",
    "원래 혜택으로 돌아와요",
  ]),
  brand: role("brand", "브랜드 즐겨찾기", [
    "브랜드와 다른 혜택이 보여요",
    "브랜드를 즐겨찾기에 넣어요",
    "해당 브랜드의 혜택만 보여요",
    "즐겨찾기를 해제해요",
  ]),
  guest: role("guest", "비회원 접근", [
    "로그인 없이 혜택을 읽어요",
    "즐겨찾기를 누르면 로그인 안내가 떠요",
    "회원 정보는 바뀌지 않아요",
  ]),
  survey: role("survey", "한 문항 설문", [
    "홈 배너 색상이 같아요",
    "답하기 전에는 보낼 수 없어요",
    "한 가지를 선택해요",
    "답변이 한 번만 보내져요",
    "응답한 설문은 다시 뜨지 않아요",
  ]),
  branch: role("survey", "후속 질문", [
    "설문을 열어요",
    "선택에 맞는 질문이 이어져요",
    "돌아가서 답을 바꿔요",
    "마지막에 고른 답만 보내져요",
  ]),
  popup: role("survey", "관심 설문", [
    "관심 조건에 맞는 설문이 떠요",
    "한 번 눌러 답변해요",
    "다시 들어와도 설문이 뜨지 않아요",
  ]),
  assistant: role("assistant", "비서의 목적 확인", [
    "비서에게 영어 공부 혜택을 물어봐요",
    "비서가 먼저 목적을 물어봐요",
    "시험 준비를 선택해요",
    "선택한 목적을 한 번만 보내요",
  ]),
};
export const ids = Object.keys(cases).filter((id) => id !== "start");
export const widths = [320, 390, 430];
export const examples = [
  "전체 테스트",
  "검색할 때 필터 숨겨지는지 봐줘",
  "부산 금정구 혜택",
  "설문",
  "브랜드",
  "비서",
];
const rules = [
  [/금정|부산|지자체|시군구|우리동네|내동네|지역|다른구|해운대/, ["local"]],
  [/필터|검색|자동완성|탐색|정렬|검색어|토익/, ["search"]],
  [/연관|관련혜택|다른검색어|추천검색|검색결과없|토익/, ["related"]],
  [/대안|대체|비슷한|자격|미충족|조건별|조건에|혜택상세/, ["detail"]],
  [/브랜드|즐겨찾기|관심기업|하루영어|기업혜택/, ["brand"]],
  [/로그인|비회원|게스트|권한/, ["guest"]],
  [/비서|영어공부|목적|대화|회화|시험준비|챗봇/, ["assistant"]],
  [/팝업|관심설문|관심사용자/, ["popup"]],
  [/후속|분기|두번째질문|이어지는질문|여러문항/, ["branch"]],
  [/한문항|한문제|한가지질문|배너/, ["survey"]],
];
export function interpret(input) {
  if (typeof input !== "string" || !input.trim() || input.length > 160) return [];
  const text = input.normalize("NFC").toLowerCase().replace(/\s+/g, "");
  if (
    /https?:|비밀번호|결제해|실제신청|계좌번호|회원탈퇴|삭제해|주민번호|신청해줘|자동신청|운영서버|배포해|실기기|아이폰앱|안드로이드앱/.test(
      text,
    )
  )
    return [];
  if (
    /^(?:앱|마지미|주요기능|기본|전부|전체|모든|모두|싹|다|한바퀴)(?:앱|흐름|기능|테스트|검사|회귀|확인|돌려|점검|실행|해|줘|해주세요|해줘|보기|봐줘|해봐|[.!?])*$/u.test(
      text,
    ) ||
    /전체테스트|모든기능|전부테스트|전체점검|회귀테스트|^all$/.test(text)
  )
    return [...ids];
  const result = new Set(rules.flatMap(([match, tests]) => (match.test(text) ? tests : [])));
  if (/설문|설문조사|설문지|응답/.test(text) && !["popup", "survey", "branch"].some((k) => result.has(k))) {
    result.add("survey");
    result.add("branch");
    result.add("popup");
  }
  if (/홈화면|첫화면|앱실행|앱열기|홈열기/.test(text) && !result.size) return ["start"];
  return [...result];
}
// Match the catalogue's 80-character limit. Reject private identifiers and links
// before saving anything or launching a browser. Never rewrite the search text.
export function lookupText(input) {
  if (typeof input !== "string" || input.length > 160 || /[\p{C}]/u.test(input)) return null;
  const q = input.trim();
  const flat = q.normalize("NFKC").replace(/\s/g, "");
  if (
    !q || [...q].length > 80 || !/[\p{L}]/u.test(flat) ||
    !/^[\p{L}\p{M}\p{N} ?!.,·()~'’%&+-]+$/u.test(q) ||
    /www\.|[a-z0-9-]+\.[a-z]{2,}|https?|[a-z0-9_-]{24,}/i.test(flat) ||
    /\d{6,}/.test(flat.replace(/[^\d]/g, "")) ||
    /비밀번호|비번|인증번호|주민번호|주민등록번호|전화번호|계좌번호|개인키|연락처|이메일|로그인해|실제신청|신청해줘|자동신청|탈퇴|배포해|결제해|삭제해|운영서버|토큰|password|apikey|bearer|secret/i.test(flat)
  ) return null;
  return q;
}

// Keep explicit UI-inspection requests separate from catalogue searches, even
// when a benefit keyword also happens to be the name of a fixed example.
export function requestPlan(input) {
  if (typeof input !== "string") return {};
  const hint = input.normalize("NFC").toLowerCase().replace(/\s+/g, "");
  const selected = interpret(input);
  const scenario = /테스트|검사|점검|필터|숨겨|숨는|확인해|표시되|보이는지|되는지|뜨는지|봐줘|검증|동작|회귀/.test(hint)
    || /^(?:all|전체|전부|모두|검색|지역|금정구|설문|한문항|브랜드|비서|로그인|비회원|홈열기|홈화면|즐겨찾기|팝업|앱실행)$/.test(hint);
  if (scenario) return selected.length ? { selected } : {};
  const query = lookupText(input);
  return query === null ? {} : { query };
}

export function plan(selected) {
  if (!Array.isArray(selected) || !selected.length || selected.length > ids.length + 1)
    throw new Error("selection");
  const jobs = [],
    seen = new Set(),
    pending = new Set();
  function visit(key) {
    if (typeof key !== "string" || !Object.hasOwn(cases, key) || pending.has(key))
      throw new Error("selection");
    if (seen.has(key)) return;
    pending.add(key);
    const { owner, needs, steps, label } = cases[key];
    needs.forEach(visit);
    seen.add(key);
    pending.delete(key);
    jobs.push({ key, owner, needs, label, total: steps.length, status: "waiting", frames: [] });
  }
  selected.forEach(visit);
  return jobs;
}

/** Same build, same viewport. Reuse only a previously verified start check. */
export function retrySelection(previous) {
  const startFailed = previous.jobs.some((j) => j.key === "start" && j.status === "failed");
  return previous.jobs
    .filter((j) => j.status === "failed" || (startFailed && j.status === "blocked"))
    .map((j) => j.key);
}

export function buildRun({ id, selected, query, width, previous, revision, owner }) {
  if (!widths.includes(width)) throw new Error("width");
  if (query !== undefined) {
    const q = lookupText(query);
    if (q === null || selected !== undefined) throw new Error("query");
    const { owner: role, needs, steps, label } = lookup;
    return {
      id, owner, width, revision, query: q, title: "검색 · " + q, created: Date.now(), status: "queued",
      jobs: [{ key: "lookup", owner: role, needs, label, total: steps.length, status: "waiting", frames: [] }],
      ...(previous ? { retryOf: previous.id } : {}),
    };
  }
  let jobs = plan(selected);
  const reuse =
    previous?.status === "failed" &&
    revision === previous.revision &&
    width === previous.width &&
    (previous.jobs.some((j) => j.key === "start" && j.status === "passed") ||
      (previous.reused?.includes("start") && !previous.jobs.some((j) => j.key === "start")));
  if (reuse && !selected.includes("start")) jobs = jobs.filter((j) => j.key !== "start");
  const names = [...new Set(jobs.filter((j) => j.key !== "start").map((j) => roles[j.owner].name))];
  const title =
    jobs.length === Object.keys(cases).length
      ? "전체 테스트"
      : names.length > 3
        ? names[0] + " 외 " + (names.length - 1) + "개 분야"
        : names.length
          ? names.join(" · ")
          : "홈 열기";
  return {
    id,
    title,
    width,
    owner,
    revision,
    created: Date.now(),
    status: "queued",
    jobs,
    ...(previous ? { retryOf: previous.id } : {}),
    ...(reuse ? { reused: ["start"] } : {}),
  };
}
