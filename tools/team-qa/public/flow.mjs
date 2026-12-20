// Captured states are local to a check. Each check starts with a fresh browser context.
// A dashed connector records the shared home prerequisite, never a tap between checks.
const titles = {
  lookup: ["앱 시작", "비회원 홈", "혜택 탐색", "검색창", "검색어 입력", "검색 결과"],
  start: ["홈", "주요 메뉴"],
  search: ["혜택 탐색", "검색창", "추천 검색어", "검색 결과", "검색 닫기"],
  local: ["금정구 혜택", "지역 확인", "지역 검색"],
  related: ["토익 검색", "연관 혜택", "결과 없음"],
  detail: ["혜택 상세", "자격 조건", "비슷한 혜택", "상세 복귀"],
  brand: ["브랜드 상세", "즐겨찾기", "브랜드 혜택", "저장 해제"],
  guest: ["비회원 상세", "로그인 안내", "저장 확인"],
  survey: ["설문 배너", "한 문항 설문", "답변 선택", "답변 완료", "홈 복귀"],
  branch: ["첫 질문", "후속 질문", "답변 변경", "설문 완료"],
  popup: ["관심 설문", "선택 완료", "탐색 복귀"],
  assistant: ["비서 대화", "목적 질문", "시험 준비", "요청 확인"],
};

const shortTitles = {
  lookup: ["시작", "홈", "탐색", "검색", "입력", "결과"],
  start: ["홈", "메뉴"],
  search: ["탐색", "검색", "추천", "결과", "닫기"],
  local: ["금정구", "지역", "검색"],
  related: ["토익", "연관", "없음"],
  detail: ["상세", "자격", "대안", "복귀"],
  brand: ["브랜드", "저장", "혜택", "해제"],
  guest: ["비회원", "로그인", "확인"],
  survey: ["배너", "설문", "선택", "완료", "복귀"],
  branch: ["질문", "후속", "변경", "완료"],
  popup: ["관심", "선택", "복귀"],
  assistant: ["비서", "질문", "시험", "확인"],
};
export const card = { width: 116, height: 250 };
export const frameKey = (key, nn) => key + "-" + nn;
export const adminBase =
  typeof location !== "undefined" && location.pathname === "/bff/team/board" ? "/bff/team" : "";
export const imageURL = (run, key, nn) => adminBase + "/screens/" + run + "/" + key + "/" + nn + ".png";

function series(run) {
  let index = 0;
  return run.jobs.map((job) => {
    const nodes = new Map(),
      links = [];
    let previous;
    for (const frame of job.frames) {
      const view = frameKey(job.key, frame.view);
      const id = nodes.has(view) ? view : frameKey(job.key, frame.nn);
      if (!nodes.has(id)) {
        nodes.set(id, {
          id,
          key: job.key,
          title: titles[job.key]?.[Number(frame.nn) - 1] || job.label,
          short: shortTitles[job.key]?.[Number(frame.nn) - 1] || job.label,
          label: job.label,
          src: imageURL(run.id, job.key, frame.nn),
          column: nodes.size,
          visits: [],
          failed: false,
        });
      }
      const node = nodes.get(id);
      if (!frame.success || (job.status === "failed" && job.at === Number(frame.nn))) node.failed = true;
      node.visits.push({ index, frame });
      // The check order stays intact, even for repeated assertions on the same screen.
      if (previous && previous !== node) {
        links.push({
          from: previous,
          to: node,
          key: job.key,
          index,
          kind: previous.column > node.column ? "return" : "next",
        });
      }
      previous = node;
      index++;
    }
    return { key: job.key, nodes: [...nodes.values()], links };
  });
}

export function screenMap(run, filter = "", narrow = false) {
  const all = series(run);
  const paths = filter ? all.filter((p) => p.key === filter) : all;
  const home = paths.find((p) => p.key === "start");
  const branches = paths.filter((p) => p !== home);
  const origin = home?.nodes.at(-1);
  const nodes = paths.flatMap((p) => p.nodes);
  const links = paths.flatMap((p) => p.links);
  const dual = !!origin && branches.length > 5;
  const split = dual ? Math.ceil(branches.length / 2) : 0;
  const lanes = [branches.slice(0, split), branches.slice(split)];
  const pitch = dual ? 232 : 198;
  const row = narrow && !filter ? 470 : 348;
  const widest = Math.max(...lanes.map((lane) => lane.length), 1);
  const bend = widest > 2 ? 60 : 18;
  const byStep = new Map();
  const place = (n, x, y) => {
    n.x = x;
    n.y = y;
    for (const { index } of n.visits) byStep.set(index, n);
  };
  if (home) home.nodes.forEach((n, i) => place(n, (i + 1 - home.nodes.length) * pitch, 0));
  lanes.forEach((lane, side) => {
    const direction = side ? 1 : -1;
    lane.forEach((path, i) => {
      const y = (i - (lane.length - 1) / 2) * row;
      const start = origin ? pitch + bend : 0;
      path.nodes.forEach((n, j) => {
        // Leave the earlier home states clear on both sides.
        const shift = !side && home ? (home.nodes.length - 1) * pitch : 0;
        place(n, direction * (start + shift + j * pitch), y);
      });
      if (origin && path.nodes.length) {
        links.push({
          from: !side ? home.nodes[0] : origin,
          to: path.nodes[0],
          key: path.key,
          kind: "branch",
          index: path.nodes[0].visits[0].index,
        });
      }
    });
  });
  const xs = nodes.map((n) => n.x);
  const ys = nodes.map((n) => n.y);
  const bounds = {
    left: Math.min(0, ...xs) - card.width / 2 - 49,
    right: Math.max(0, ...xs) + card.width / 2 + 49,
    top: Math.min(0, ...ys) - card.height / 2 - 52,
    bottom: Math.max(0, ...ys) + card.height / 2 + (narrow ? 142 : 98),
  };
  return { nodes, links, byStep, bounds };
}

const point = (x, y) => x + " " + y;
export function arrow({ from: a, to: b, kind }) {
  const dir = Math.sign(b.x - a.x);
  if (kind === "return") {
    const top = a.y - card.height / 2 - 7;
    return (
      "M" +
      point(a.x, top) +
      " C" +
      point(a.x, top - 40) +
      " " +
      point(b.x, top - 40) +
      " " +
      point(b.x, top)
    );
  }
  const sx = a.x + dir * (card.width / 2 + 7);
  const ex = b.x - dir * (card.width / 2 + 8);
  const mid = (sx + ex) / 2;
  return "M" + point(sx, a.y) + " C" + point(mid, a.y) + " " + point(mid, b.y) + " " + point(ex, b.y);
}
