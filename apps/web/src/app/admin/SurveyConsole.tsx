"use client";

import Image from "next/image";
import { useEffect, useRef, useState } from "react";
import { adminApi, ApiError, type AdminSurvey, type SurveyChange, type SurveyDraft, type SurveyQuestion } from "@/lib/api";
import BehaviorSection from "./BehaviorSection";
import SurveyResults from "./SurveyResults";
import { artNames, clean, draftFor, invalid, kst, newQuestion, questionDepths, stateOf, withoutBranch } from "./surveyModel";
import s from "./survey.module.css";

const views = ["설문 편집", "설문 결과", "이용 통계"] as const;
type View = typeof views[number];
type List = Awaited<ReturnType<typeof adminApi.surveys>>;

function errorText(err: unknown) {
  if (err instanceof ApiError && err.status === 400 && err.body && typeof err.body === "object" && "error" in err.body && typeof err.body.error === "string") return err.body.error;
  if (err instanceof ApiError && err.status === 403) return "관리자 권한을 확인해 주세요.";
  return "처리 결과를 확인하지 못했습니다. 다시 저장하기 전에 목록을 새로 고쳐 주세요.";
}

export default function SurveyConsole() {
  const [view, setView] = useState<View>(views[0]);
  const [list, setList] = useState<List>();
  const [active, setActive] = useState("");
  const [refresh, reload] = useState(0);
  const [failed, setFailed] = useState(false);
  const [message, notify] = useState("");
  const [busy, setBusy] = useState(false);
  const dirty = useRef(false);
  const selected = list?.items.find(r => r.id === active);
  useEffect(() => {
    let current = true;
    adminApi.surveys().then(data => {
      if (!current) return;
      setList(data);
      setActive(prev => data.items.some(r => r.id === prev) ? prev : data.items[0]?.id ?? "");
    }).catch(() => { if (current) setFailed(true); });
    return () => { current = false; };
  }, [refresh]);
  useEffect(() => {
    const guard = (event: BeforeUnloadEvent) => {
      if (dirty.current) { event.preventDefault(); event.returnValue = true; }
    };
    window.addEventListener("beforeunload", guard);
    return () => window.removeEventListener("beforeunload", guard);
  }, []);
  function reset(action: () => void) {
    if (busy || (dirty.current && !window.confirm("저장하지 않은 내용을 지울까요?"))) return;
    dirty.current = false;
    notify("");
    action();
  }
  function refreshList(id: string, text = "") {
    dirty.current = false;
    setList(undefined);
    setActive(id);
    notify(text);
    setFailed(false);
    reload(n => n + 1);
  }
  async function save(change: SurveyChange) {
    const res = await adminApi.changeSurvey(change);
    refreshList(res.id, change.action === "end" ? "게시를 종료했습니다." : change.action === "draft" ? "초안을 저장했습니다."
      : change.starts > kst() ? "게시를 예약했습니다." : "설문을 게시했습니다.");
  }

  return <section className={s.console} aria-label="설문 관리와 이용 통계">
    <header className={s.row}>
      <h2>설문 관리와 이용 통계</h2>
      {view !== views[2] && <div className={s.tools}>
        {list && list.items.length > 0 && <select aria-label="설문 버전 선택" value={active} disabled={busy}
          onChange={e => { const id = e.target.value; reset(() => setActive(id)); }}>
          <option value="">새 설문</option>
          {list.items.map(r => <option key={r.id} value={r.id}>{r.payload.name} · v{r.version} · {stateOf(r)}</option>)}
        </select>}
        <button className={s.outline} disabled={busy} onClick={() => reset(() => refreshList(active))}>새로 고침</button>
        {selected && <button className={s.outline} disabled={busy} onClick={() => reset(() => { setActive(""); setView(views[0]); })}>새 설문</button>}
      </div>}
    </header>
    <nav aria-label="설문 관리 메뉴" className={s.tabs}>
      {views.map(v => <button key={v} aria-pressed={view === v} disabled={busy} onClick={() => {
        if (view === v) return;
        reset(() => setView(v));
      }}>{v}</button>)}
    </nav>
    {view === views[2] ? <BehaviorSection /> : failed ? <p role="alert" className={s.error}>설문 목록을 불러오지 못했습니다. 새로 고침을 눌러 다시 시도해 주세요.</p>
      : !list ? <p role="status">설문을 불러오는 중입니다.</p>
      : <>
        {message && <p className={s.notice} role="status">{message}</p>}
        {view === views[0] ? <Editor key={active} record={selected} canTarget={list.interest_enabled}
          changed={value => { dirty.current = value; notify(""); }} busy={busy} setBusy={setBusy} save={save} />
          : selected && selected.state !== "draft" ? <SurveyResults key={active} row={selected} />
          : <div className={s.card}>위 목록에서 게시했거나 종료한 설문을 선택하면 버전별 결과를 볼 수 있습니다.</div>}
      </>}
  </section>;
}

type EditorProps = {
  record?: AdminSurvey;
  canTarget: boolean;
  changed: (dirty: boolean) => void;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  save: (change: SurveyChange) => Promise<void>;
};

function Editor({ record, canTarget, changed, busy, setBusy, save }: EditorProps) {
  const [draft, update] = useState(() => draftFor(record));
  const [copy, setCopy] = useState(false);
  const [showBanner, toggleBanner] = useState(!record);
  const [error, setError] = useState("");
  const submitting = useRef(false);
  const locked = !!record && record.state !== "draft" && !copy;
  const payload = draft.payload;
  const { questions, interest } = payload;
  const depths = questionDepths(questions);
  function set(values: Partial<SurveyDraft>) {
    changed(true);
    setError("");
    update({ ...draft, ...values });
  }
  function patch(values: Partial<SurveyDraft["payload"]>) {
    set({ payload: { ...payload, ...values } });
  }
  function question(index: number, values: Partial<SurveyQuestion>) {
    patch({ questions: questions.map((q, i) => i === index ? { ...q, ...values } : q) });
  }
  function add(index: number, option: number) {
    const rows = questions.map((q, i) => i === index
      ? { ...q, next: q.next.map((n, j) => j === option ? questions.length : n) } : q);
    patch({ questions: [...rows, newQuestion()] });
  }
  async function commit(action: SurveyChange["action"]) {
    if (submitting.current) return;
    let change: SurveyChange;
    if (action === "end") {
      if (!record || !locked || !window.confirm("이 버전의 게시를 종료할까요? 종료 후에는 새 버전으로만 게시할 수 있습니다.")) return;
      change = { action, id: record.id, revision: record.revision };
    } else {
      const valid = clean(draft);
      const reason = invalid(valid, action === "publish");
      if (reason) { if (!valid.payload.title || !valid.payload.caption) toggleBanner(true); setError(reason); return; }
      if (action === "publish" && !window.confirm(`${valid.starts}부터 ${valid.ends}까지 ‘${valid.payload.name}’ 설문을 게시할까요? 게시 후에는 내용과 기간이 잠깁니다.`)) return;
      const source = copy ? { copy_from: record?.id } : record ? { id: record.id, revision: record.revision } : {};
      change = { ...valid, ...source, action };
    }
    submitting.current = true;
    setBusy(true);
    setError("");
    try { await save(change); }
    catch (err) { setError(errorText(err)); }
    finally { submitting.current = false; setBusy(false); }
  }
  return <div className={s.columns}>
    <div className={s.card}>
      <div className={s.row}>
        <h3>{interest ? "관심 사용자 팝업" : "홈 배너 설문"}</h3>
        <div className={s.tools}><span className={s.badge}>{copy ? "새 버전" : `v${record?.version ?? 1}`}</span>
          <span className={s.state}>{locked && record ? stateOf(record) : "초안"}</span></div>
      </div>
      <fieldset disabled={busy || locked} className={s.form}>
        <label>캠페인 이름<input maxLength={45} placeholder="예) 겨울방학 혜택 수요 조사" value={payload.name} onChange={e => patch({ name: e.target.value })} /></label>
        <div className={s.pair}>
          <label>시작일<input type="date" value={draft.starts} onChange={e => set({ starts: e.target.value })} /></label>
          <label>종료일<input type="date" min={draft.starts} value={draft.ends} onChange={e => set({ ends: e.target.value })} /></label>
        </div>
        <details className={s.drawer} open={showBanner} onToggle={e => toggleBanner(e.currentTarget.open)}>
          <summary>배너 문구와 이미지</summary>
          <div className={s.form}>
            <label>배너 제목<input value={payload.title} maxLength={26} placeholder="이번 방학, 어떤 혜택이 필요하세요?" onChange={e => patch({ title: e.target.value })} /></label>
            <div className={s.pair}>
              <label>버튼 문구<input value={payload.caption} maxLength={12} placeholder="혜택 고르기" onChange={e => patch({ caption: e.target.value })} /></label>
              <label>앱 이미지<select value={payload.art} onChange={e => patch({ art: e.target.value as typeof payload.art })}>
                {Object.entries(artNames).map(([key, label]) => <option key={key} value={key}>{label}</option>)}
              </select></label>
            </div>
            <p className={s.note}>기존 앱 이미지 중에서 선택할 수 있습니다. 게시 전 사용 권리를 확인해 주세요.</p>
          </div>
        </details>
        {questions.map((q, i) => <div className={s.form} key={i}>
          <label>질문 {i + 1} · 하나만 선택<input maxLength={45} placeholder="어떤 혜택이 필요하세요?" value={q.text} onChange={e => question(i, { text: e.target.value })} /></label>
          <div className={s.form}>
            <span>선택지</span>
            <div className={s.pair}>{q.options.map((o, j) => <input key={j} aria-label={`질문 ${i + 1} 선택지 ${j + 1}`}
              value={o} placeholder={`선택지 ${j + 1}`} maxLength={16} onChange={e => question(i, { options: q.options.map((v, k) => j === k ? e.target.value : v) })} />)}</div>
          </div>
          {!interest && (depths[i] < 3 || q.next.some(n => n != null)) && <details className={s.drawer}>
            <summary>선택지별 후속 질문 · {q.next.filter(n => n != null).length}개 연결</summary>
            <div className={s.form}>{q.options.map((o, j) =>
              <label key={j}>{o || `선택지 ${j + 1}`}
                <select aria-label={`질문 ${i + 1} 선택지 ${j + 1}의 다음 문항`} value={q.next[j] ?? ""} onChange={e => {
                  const value = e.target.value;
                  if (value === "add") { add(i, j); return; }
                  question(i, { next: q.next.map((n, k) => j === k ? value === "" ? null : Number(value) : n) });
                }}>
                  <option value="">응답 제출</option>
                  {questions.map((item, k) => k > i && <option key={k} value={k}>{k + 1}. {item.text || "새 질문"}</option>)}
                  {questions.length < 21 && depths[i] < 3 && <option value="add">후속 질문 추가</option>}
                </select>
              </label>)}</div>
          </details>}
          {i > 0 && <button className={s.outline} onClick={() => {
            if (window.confirm("이 질문과 이 질문에만 연결된 후속 질문을 삭제할까요?")) patch({ questions: withoutBranch(questions, i) });
          }}>질문 {i + 1} 삭제</button>}
        </div>)}
        <div className={s.setting}>
          <div className={s.row}><strong>관심 사용자 팝업</strong>
            {!canTarget ? <span className={s.badge}>비활성</span> :
              <label className={s.check}><input type="checkbox" checked={!!interest} disabled={questions.length !== 1}
                onChange={e => patch({ interest: e.target.checked ? { program_id: "", days: 14, min_days: 2, gap_days: 30 } : null })} /> 팝업으로 게시</label>}
          </div>
          <p className={s.note}>{canTarget ? "한 문항 설문만 가능합니다. 홈 배너와 동시에 노출되지 않습니다." : "노출 조건과 빈도 검증을 마친 뒤 사용할 수 있습니다."}</p>
          {interest && <div className={s.form}>
            <label>공개 혜택 ID<input value={interest.program_id} onChange={e => patch({ interest: { ...interest, program_id: e.target.value } })} /></label>
            {([["days", "관심 기간 (2~90일)"], ["min_days", "최소 활동 일수 (2일 이상)"], ["gap_days", "팝업 간격 (1~365일)"]] as const).map(([k, title]) =>
              <label key={k}>{title}<input type="number" min={k === "gap_days" ? 1 : 2} max={k === "gap_days" ? 365 : k === "days" ? 90 : interest.days}
                value={interest[k] || ""} onChange={e => patch({ interest: { ...interest, [k]: Number(e.target.value) } })} /></label>)}
          </div>}
        </div>
      </fieldset>
      {error && <p role="alert" className={s.error}>{error}</p>}
      <div className={s.actions}>{locked && record ? <>
        {stateOf(record) !== "종료" && <button className={s.outline} disabled={busy} onClick={() => commit("end")}>종료하기</button>}
        <button className={s.primary} disabled={busy} onClick={() => { setCopy(true); set(draftFor(record, true)); }}>새 버전 만들기</button>
      </> : <>
        <button className={s.outline} disabled={busy} onClick={() => commit("draft")}>초안 저장</button>
        <button className={s.primary} disabled={busy || (!!interest && !canTarget)} onClick={() => commit("publish")}>{draft.starts > kst() ? "게시 예약" : "게시하기"}</button>
      </>}</div>
    </div>
    <Preview key={JSON.stringify(questions.map(q => q.next))} draft={draft} />
  </div>;
}

function Preview({ draft }: { draft: SurveyDraft }) {
  const { title, caption, art, questions, interest } = draft.payload;
  const [path, go] = useState<(number | null)[]>([0]);
  const index = path[path.length - 1];
  const q = index == null ? null : questions[index];
  return <aside className={s.stack}>
    <div className={s.card}>
      <div className={s.row}><h3>미리보기</h3><span className={s.badge}>{interest ? "팝업" : "홈 배너"}</span></div>
      {!interest && <div className={s.banner}>
        <div><span>{questions.length === 1 ? "한 문항 설문" : "빠른 설문"}</span>
          <strong>{title || "배너 제목"}</strong>
          <small>{caption || "버튼 문구"}</small></div>
        <Image unoptimized src={`/survey/${art}.webp`} width={82} height={82} alt={artNames[art]} />
      </div>}
      <div className={s.example}>
        {q ? <>
          <strong>{q.text || "질문을 입력해 주세요"}</strong>
          {q.options.map((o, j) => <button key={j} onClick={() => go([...path, q.next[j]])}>{o || `선택지 ${j + 1}`}</button>)}
        </> : <strong>답변해 주셔서 고마워요</strong>}
        {path.length > 1 && <div className={s.tools}>
          <button className={s.outline} onClick={() => go(path.slice(0, -1))}>이전</button>
          <button className={s.outline} onClick={() => go([0])}>처음부터</button>
        </div>}
      </div>
      <ul className={s.checklist}>
        <li>게시 기간에만 노출</li><li>이 버전에 응답한 회원은 제외</li><li>게시 후에는 새 버전으로 수정</li>
      </ul>
    </div>
    <p className={s.notice}>선택지를 눌러 다음 질문을 확인하세요. 미리보기 응답은 저장되지 않습니다.</p>
  </aside>;
}
