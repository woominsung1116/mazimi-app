import { context, programs, profile } from "../design/fixtures.mjs";

const brand = { id: "154e1cf8-4328-45d8-80d6-31a12045d58b", name: "하루영어", is_primary: true };
const catalog = [
  [
    "청년 월세 한시 지원",
    "부산청년센터",
    "월세 부담을 덜 수 있도록 매달 주거비를 지원해요.",
    "policy",
    "housing",
    2,
  ],
  [
    "대학생 생활비 장학금",
    "다온장학재단",
    "지역 대학생에게 생활비 장학금을 지급해요.",
    "scholarship",
    "education",
    4,
  ],
  [
    "청년 토익 응시료 지원",
    "부산청년센터",
    "졸업 후 취업을 준비하는 청년에게 토익 응시료를 지원해요.",
    "policy",
    "education",
    6,
  ],
  [
    "대학생 토익 강의 할인",
    "하루영어",
    "대학생 인증 후 토익 강의를 할인받을 수 있어요.",
    "corporate_benefit",
    "education",
    12,
  ],
  [
    "청년 어학시험 응시료 지원",
    "부산인재센터",
    "어학시험 응시료를 연 1회 지원해요.",
    "policy",
    "education",
    16,
  ],
  [
    "영어 교재 구입 장학금",
    "새봄장학재단",
    "외국어 시험을 준비하는 대학생에게 교재비를 지원해요.",
    "scholarship",
    "education",
    18,
  ],
  [
    "대학생 영어 회화 수강권",
    "하루영어",
    "영어 회화 강좌를 한 달 동안 무료로 들어보세요.",
    "corporate_benefit",
    "education",
    22,
  ],
  [
    "겨울방학 취업 캠프",
    "부산청년센터",
    "자기소개서부터 모의 면접까지 함께 준비해요.",
    "policy",
    "employment",
    25,
  ],
  [
    "해외 교환학생 장학금",
    "새봄장학재단",
    "교환학생으로 선발된 대학생에게 체재비를 지원해요.",
    "scholarship",
    "education",
    28,
  ],
  [
    "대학생 AI 구독 할인",
    "노트랩",
    "학교 이메일로 인증하면 학기 중 구독료를 할인받을 수 있어요.",
    "corporate_benefit",
    "education",
    30,
  ],
  ["금정구 도서비 지원", "금정구청", "금정구 주민 전용 혜택입니다.", "policy", "education", 32],
  ["해운대구 도서비 지원", "해운대구청", "해운대구 주민 전용 혜택입니다.", "policy", "education", 32],
  ["부산 전체 도서비 지원", "부산광역시", "부산 전역 주민을 위한 혜택입니다.", "policy", "education", 32],
];
export const buildItems = (now = Date.now()) =>
  catalog.map(([title, provider_name, summary, program_type, field_category, days], i) => {
    const end = new Date(now + days * 86400000).toISOString();
    const id = "11111111-1111-4111-8111-" + String(i + 1).padStart(12, "0");
    const condition_status =
      i === 2
        ? { status: "failed" }
        : i === 0 || i === 4 || i === 6
          ? { status: "all_met", met: 3, total: 3 }
          : { status: "partial", met: 2, total: 3 };
    return {
      ...programs[0],
      id,
      title,
      brands: [3, 6].includes(i) ? [brand] : [],
      provider_name,
      summary,
      program_type,
      field_category,
      condition_status,
      days,
      deadline_at: end,
      application_end_at: end,
      provider_category: program_type === "corporate_benefit" ? "corporate" : program_type,
      corporate_category: program_type === "corporate_benefit" ? "study" : null,
      benefit_amount_monthly: i === 0 ? 200000 : null,
      benefit_amount_once: i === 2 ? 50000 : null,
      regions: ["busan"],
      min_age: 19,
      max_age: 34,
      required_documents: (i === 2 ? ["응시 확인서", "결제 영수증"] : ["재학증명서"]).map(
        (document_name, j) => ({ id: "doc" + j, document_name, description: null, is_required: true }),
      ),
    };
  });

const stages = [
  ["discover", "발견", "done"],
  ["eligibility", "자격 확인", "current"],
  ["documents", "서류 준비", "upcoming"],
  ["apply", "신청", "upcoming"],
].map(([stage, label, state]) => ({ stage, label, state }));
const checks = [
  { label: "연령", status: "pass", detail: "만 19~34세" },
  { label: "거주지", status: "pass", detail: "부산광역시 거주" },
  { label: "학적", status: "fail", detail: "대학 졸업자만 신청할 수 있어요." },
  { label: "응시 이력", status: "unknown", detail: "올해 토익에 응시했는지 확인해 주세요." },
];

function survey(key) {
  const end = [null, null, null, null];
  const questions = [
    { text: "이번 방학, 어떤 혜택이 필요하세요?", options: ["어학", "자격증", "여행", "취업"], next: end },
  ];
  if (key === "branch") {
    questions[0].next = [1, null, null, null];
    questions.push({
      text: "어떤 어학 혜택이 필요한가요?",
      options: ["응시료", "강의", "교재", "회화"],
      next: end,
    });
  }
  const today = new Date(Date.now() + 9 * 3600_000).toISOString().slice(0, 10);
  return {
    id: "3de7dd17-1d79-44a5-a138-012632f8c20c",
    version: 1,
    title: questions[0].text,
    caption: "혜택 고르기",
    art: "policy",
    starts: today,
    ends: today,
    questions,
  };
}

export async function device(browser, base, key, width) {
  const items = buildItems();
  const errors = [],
    seen = [],
    answers = [],
    goals = [],
    writes = [];
  const ctx = await context(browser, {
    signedIn: key !== "guest",
    consented: true,
    agent: true,
    errors,
    width,
    height: width === 320 ? 693 : width === 430 ? 932 : 844,
  });
  let favorite = false,
    popup = false;
  const headers = {
    "access-control-allow-origin": "*",
    "access-control-allow-headers": "*",
    "access-control-allow-methods": "*",
  };
  const test = survey(key);
  const session = { id: items[0].id, title: "영어 공부", runs: [], messages: [] };
  await ctx.route("**/api/v1/**", async (route) => {
    const req = route.request(),
      url = new URL(req.url()),
      p = url.pathname.slice(7),
      params = url.searchParams;
    const method = req.method();
    if (method === "OPTIONS") return route.fulfill({ status: 204, headers });
    const body = method === "GET" || !req.postData() ? null : req.postDataJSON();
    if (method !== "GET") writes.push({ method, p });
    const current = items.find((it) => p.split("/")[2] === it.id);
    let json;
    if (p === "/profile")
      json = {
        profile: {
          ...profile,
          nickname: "하린",
          city_code: "26410",
          enrollment_status: "enrolled",
          employment_status: "unemployed",
        },
        completeness: 80,
      };
    else if (p === "/my/applications" || p.includes("saved")) json = { items: [], total: 0 };
    else if (p === "/programs" || p === "/campus/programs") {
      const q = params.get("q"),
        district = params.get("district");
      seen.push(Object.fromEntries(params));
      const list = items.filter((it, i) => {
        if (key !== "local" && i > 9) return false;
        if (key === "local" && i < 10) return false;
        if (district && (i === 10 || i === 11) && (i === 10 ? "26410" : "26350") !== district) return false;
        if (params.has("brand_id") && !it.brands.some((b) => b.id === params.get("brand_id"))) return false;
        if (params.has("provider") && it.provider_category !== params.get("provider")) return false;
        return !q || it.title.includes(q) || it.provider_name.includes(q);
      });
      json = { items: list, total: list.length, has_next: false, page: 1 };
    } else if (p === "/recommendations/status") {
      const ids = params.get("ids")?.split(",") ?? [];
      json = {
        items: items
          .filter((i) => ids.includes(i.id))
          .map((i) => ({ program_id: i.id, condition_status: i.condition_status })),
      };
    } else if (p === "/recommendations")
      json = {
        items: items
          .slice(0, 5)
          .filter((_, i) => i !== 2)
          .map((i) => ({
            ...i,
            program_id: i.id,
            deadline: i.deadline_at,
            reasons: [i.summary],
            missing_checks: [],
            eligibility_status: "unknown",
            match_score: 80,
          })),
        total_available: 4,
        estimated_monthly: 200000,
        estimated_semester: 0,
      };
    else if (p.endsWith("/submission")) json = { connector: null, submission: null };
    else if (p.endsWith("/handoff")) json = { journey: null };
    else if (current && p.endsWith("/assistant"))
      json = {
        version: 1,
        program_id: current.id,
        title: current.title,
        mode: "rules",
        eligibility: {
          status: current === items[2] ? "fail" : "unknown",
          checks:
            current === items[2]
              ? checks
              : [
                  { label: "학적", detail: "대학교 재학생", status: "pass" },
                  { label: "학생 인증", detail: "학교 이메일 인증이 필요해요.", status: "unknown" },
                ],
          missing_fields: [],
          profile_version: 1,
        },
      };
    else if (current && p.endsWith(current.id)) json = { ...current, application_progress: stages };
    else if (p === "/brands/" + brand.id + "/favorite") {
      if (method === "PUT") favorite = body?.favorite;
      json = { favorite };
    } else if (p === "/brands/" + brand.id) json = { ...brand, benefit_count: 2 };
    else if (p === "/surveys/home")
      json = { survey: ["survey", "branch"].includes(key) && !answers.length ? test : null };
    else if (p === "/surveys/interest")
      json = { survey: key === "popup" && !popup && !answers.length ? test : null };
    else if (p === "/surveys/" + test.id + "/respond") {
      if (body?.action === "show") popup = true;
      if (body?.action === "complete") answers.push(body.choices);
      json = { completed: !!answers.length };
    } else if (p === "/my/ai-training-consent")
      json = { status: "denied", should_prompt: false, version: 1 };
    else if (p === "/assistant/conversations") json = method === "POST" ? session : { items: [] };
    else if (p === "/assistant/conversations/" + session.id) json = session;
    else if (p.endsWith("/messages")) {
      goals.push(body?.goal);
      json = { run_id: session.id, status: "completed", existing: false };
    } else if (p === "/assistant/runs/" + session.id)
      json = {
        id: session.id,
        conversation_id: session.id,
        status: "completed",
        planner: "fast_path",
        goal_kind: "search",
        steps: [],
        results: [],
        confirmations: [],
        created_at: new Date().toISOString(),
        message: {
          answer: "어학시험 응시료를 지원하는 혜택을 찾았어요.",
          verdict: "not_evaluated",
          citations: [],
          suggested_actions: [],
          missing_profile_fields: [],
          warnings: [],
        },
      };
    else return route.fallback();
    return route.fulfill({ status: 200, headers, json });
  });
  // Only the local Expo bundle and intercepted fixture API are reachable.
  await ctx.route("**/*", (route) => {
    const url = new URL(route.request().url());
    if (url.origin === base) return route.fallback();
    if (url.protocol === "http:" && url.hostname === "127.0.0.1" && url.pathname.startsWith("/api/v1/"))
      return route.fallback();
    errors.push("외부 연결 차단");
    return route.abort("blockedbyclient");
  });
  await ctx.routeWebSocket(/.*/, (ws) => {
    errors.push("외부 연결 차단");
    ws.close();
  });
  return { items, ctx, errors, seen, answers, goals, writes, favorite: () => favorite, survey: test };
}
