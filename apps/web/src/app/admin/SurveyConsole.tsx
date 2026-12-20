"use client";

import Image from "next/image";
import { useEffect, useRef, useState } from "react";
import {
  adminApi,
  ApiError,
  type AdminSurvey,
  type SurveyChange,
  type SurveyDraft,
  type SurveyQuestion,
} from "@/lib/api";
import CampaignSync from "./CampaignSync";
import ProgramSearch from "./ProgramSearch";
import BehaviorSection from "./BehaviorSection";
import SurveyResults from "./SurveyResults";
import {
  artNames,
  clean,
  draftFor,
  invalid,
  kst,
  newQuestion,
  questionDepths,
  stateOf,
  withoutBranch,
} from "./surveyModel";
import s from "./survey.module.css";

const views = ["목록", "설문 결과", "이용 통계"] as const;
type View = (typeof views)[number];
type List = Awaited<ReturnType<typeof adminApi.surveys>>;

function errorText(err: unknown) {
  if (
    err instanceof ApiError &&
    err.status === 400 &&
    err.body &&
    typeof err.body === "object" &&
    "error" in err.body &&
    typeof err.body.error === "string"
  )
    return err.body.error;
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
  const selected = list?.items.find((r) => r.id === active);
  useEffect(() => {
    let current = true;
    adminApi
      .surveys()
      .then((data) => {
        if (!current) return;
        setList(data);
        setActive((prev) => (data.items.some((r) => r.id === prev) ? prev : (data.items[0]?.id ?? "")));
      })
      .catch(() => {
        if (current) setFailed(true);
      });
    return () => {
      current = false;
    };
  }, [refresh]);
  useEffect(() => {
    const guard = (event: BeforeUnloadEvent) => {
      if (dirty.current) {
        event.preventDefault();
        event.returnValue = true;
      }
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
    reload((n) => n + 1);
  }
  const [surface, open] = useState<AdminSurvey["surface"] | null>(null);
  const [prompt, ask] = useState<AdminSurvey>();
  const [removing, block] = useState(false);
  const changing = useRef(false);
  const [resend, retry] = useState<SurveyChange & { id: string; revision: number }>();
  const [removeError, setRemoveError] = useState("");
  const results = list?.items.filter((item) => item.state !== "draft") ?? [];
  const report = results.find((r) => r.id === active) ?? results[0];

  async function save(change: SurveyChange) {
    const res = await adminApi.changeSurvey(change);
    const text =
      change.action === "discard"
        ? "초안을 삭제했어요."
        : change.action === "end"
          ? "게시를 종료했어요."
          : change.action === "draft"
            ? "초안을 저장했어요."
            : change.starts > kst()
              ? "게시를 예약했어요."
              : "게시했어요.";
    retry(res.figma === "unavailable" ? { ...change, id: res.id, revision: res.revision } : undefined);
    open(null);
    refreshList(res.id, text);
  }
  async function finish() {
    if (!prompt || changing.current) return;
    changing.current = true;
    block(true);
    setRemoveError("");
    try {
      await save({
        action: prompt.state === "draft" ? "discard" : "end",
        id: prompt.id,
        revision: prompt.revision,
      });
      ask(undefined);
    } catch (err) {
      setRemoveError(errorText(err));
    } finally {
      changing.current = false;
      block(false);
    }
  }
  const edit = (type: AdminSurvey["surface"], id = "") =>
    reset(() => {
      setActive(id);
      setView(views[0]);
      open(type);
    });
  const confirm = (row: AdminSurvey) => {
    setRemoveError("");
    ask(row);
  };
  return (
    <section className={s.console} aria-label="배너·퀵 팝업">
      <header className={s.row}>
        <h2>배너·퀵 팝업</h2>
        <CampaignSync revision={refresh} retry={resend} onRetry={() => retry(undefined)} />
      </header>
      <nav aria-label="설문 관리 메뉴" className={s.tabs}>
        {views.map((v) => (
          <button
            key={v}
            aria-pressed={view === v}
            disabled={busy}
            onClick={() => {
              if (view === v && !surface) return;
              reset(() => {
                setView(v);
                open(null);
              });
            }}
          >
            {v}
          </button>
        ))}
      </nav>
      {view === views[2] ? (
        <BehaviorSection />
      ) : failed ? (
        <div className={s.row}>
          <p role="alert" className={s.error}>
            목록을 불러오지 못했어요.
          </p>
          <button className={s.outline} onClick={() => refreshList(active)}>
            다시 시도
          </button>
        </div>
      ) : !list ? (
        <p role="status">불러오는 중…</p>
      ) : (
        <>
          {message && (
            <p className={s.notice} role="status">
              {message}
            </p>
          )}
          {view === views[0] ? (
            surface ? (
              <>
                <button className={s.back} disabled={busy} onClick={() => reset(() => open(null))}>
                  ← 목록으로
                </button>
                <Editor
                  key={active || surface}
                  surface={surface}
                  record={selected}
                  canTarget={list.interest_enabled}
                  changed={(value) => {
                    dirty.current = value;
                    notify("");
                  }}
                  busy={busy}
                  setBusy={setBusy}
                  save={save}
                  confirm={confirm}
                />
              </>
            ) : (
              <>
                <div className={s.row}>
                  <div className={s.tools}>
                    <button className={s.primary} onClick={() => edit("home")}>
                      + 배너 만들기
                    </button>
                    <button className={s.outline} onClick={() => edit("interest")}>
                      + 퀵 팝업 만들기
                    </button>
                  </div>
                  <button className={s.link} onClick={() => refreshList(active)}>
                    새로 고침
                  </button>
                </div>
                {!list.items.length ? (
                  <div className={s.empty}>아직 만든 배너나 퀵 팝업이 없어요.</div>
                ) : (
                  <ul className={s.entries}>
                    {list.items.map((row) => {
                      const state = stateOf(row);
                      return (
                        <li key={row.id}>
                          <div className={s.itemTitle}>
                            <span className={s.badge}>{row.surface === "home" ? "홈 배너" : "퀵 팝업"}</span>
                            <div>
                              <strong>{row.payload.name}</strong>
                              <p className={s.note}>
                                {row.starts.replaceAll("-", ".")} – {row.ends.replaceAll("-", ".")} · v{row.version}
                              </p>
                            </div>
                          </div>
                          <span className={state === "게시 중" ? s.state : s.badge}>{state}</span>
                          <div className={s.buttons}>
                            <button className={s.outline} onClick={() => edit(row.surface, row.id)}>
                              {row.state === "draft" ? "수정" : "미리보기"}
                            </button>
                            {state !== "종료" ? (
                              <button className={s.danger} onClick={() => confirm(row)}>
                                {removeLabel(row)}
                              </button>
                            ) : (
                              <button
                                className={s.link}
                                onClick={() =>
                                  reset(() => {
                                    setActive(row.id);
                                    setView(views[1]);
                                  })
                                }
                              >
                                결과 보기
                              </button>
                            )}
                          </div>
                        </li>
                      );
                    })}
                  </ul>
                )}
              </>
            )
          ) : report ? (
            <div className={s.stack}>
              <div className={s.tools}>
                <select aria-label="설문 버전 선택" value={report.id} onChange={(e) => setActive(e.target.value)}>
                  {results.map((r) => (
                    <option key={r.id} value={r.id}>
                      {r.payload.name} · v{r.version} · {stateOf(r)}
                    </option>
                  ))}
                </select>
              </div>
              <SurveyResults key={report.id} row={report} />
            </div>
          ) : (
            <div className={s.empty}>게시한 설문이 없어요.</div>
          )}
        </>
      )}
      {prompt && (
        <Removal
          row={prompt}
          busy={removing}
          error={removeError}
          onClose={() => {
            if (!changing.current) ask(undefined);
          }}
          onConfirm={finish}
        />
      )}
    </section>
  );
}

const removeLabel = (row: AdminSurvey) =>
  row.state === "draft" ? "초안 삭제" : stateOf(row) === "게시 예약" ? "예약 취소" : "게시 종료";
function Removal({
  row,
  busy,
  error,
  onClose,
  onConfirm,
}: {
  row: AdminSurvey;
  busy: boolean;
  error: string;
  onClose: () => void;
  onConfirm: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const d = dialog.current;
    d?.showModal();
    return () => d?.close();
  }, []);
  const draft = row.state === "draft";
  const scheduled = stateOf(row) === "게시 예약";
  return (
    <dialog
      ref={dialog}
      className={s.dialog}
      aria-labelledby="removeTitle"
      aria-describedby="removeDetail"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <h3 id="removeTitle">
        {row.surface === "home" ? "배너" : "퀵 팝업"}{" "}
        {draft ? "초안을 삭제할까요?" : scheduled ? "예약을 취소할까요?" : "게시를 종료할까요?"}
      </h3>
      <p id="removeDetail">
        ‘{row.payload.name}’
        {draft
          ? "의 작성 내용이 삭제돼요. 삭제한 초안은 복구할 수 없어요."
          : scheduled
            ? "의 예약을 취소하면 사용자에게 표시되지 않아요. 다시 게시하려면 새 버전을 만들어 주세요."
            : "의 노출이 중단돼요. 지금까지 받은 응답은 설문 결과에 남아요."}
      </p>
      {error && (
        <p role="alert" className={s.error}>
          {error}
        </p>
      )}
      <div className={s.actions}>
        <button className={s.outline} disabled={busy} onClick={onClose}>
          {scheduled ? "돌아가기" : "취소"}
        </button>
        <button className={s.remove} disabled={busy} onClick={onConfirm}>
          {busy ? "처리 중…" : removeLabel(row)}
        </button>
      </div>
    </dialog>
  );
}

type EditorProps = {
  surface: AdminSurvey["surface"];
  confirm: (row: AdminSurvey) => void;
  record?: AdminSurvey;
  canTarget: boolean;
  changed: (dirty: boolean) => void;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  save: (change: SurveyChange) => Promise<void>;
};

function Editor({ record, surface, confirm, canTarget, changed, busy, setBusy, save }: EditorProps) {
  const [draft, update] = useState(() => {
    const next = draftFor(record);
    if (!record && surface === "interest")
      next.payload.interest = { program_id: "", days: 14, min_days: 2, gap_days: 30 };
    return next;
  });
  const [copy, setCopy] = useState(false);
  const [showBanner, toggleBanner] = useState(true);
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
    patch({ questions: questions.map((q, i) => (i === index ? { ...q, ...values } : q)) });
  }
  function add(index: number, option: number) {
    const rows = questions.map((q, i) =>
      i === index ? { ...q, next: q.next.map((n, j) => (j === option ? questions.length : n)) } : q,
    );
    patch({ questions: [...rows, newQuestion()] });
  }
  async function commit(action: "draft" | "publish") {
    if (submitting.current) return;
    let change: SurveyChange;
    {
      const valid = clean(draft);
      if (interest) {
        valid.payload.title = Array.from(valid.payload.questions[0].text || valid.payload.name)
          .slice(0, 26)
          .join("");
        valid.payload.caption = "답변하기";
        if (!interest.program_id) {
          setError("관심 혜택을 검색해 선택해 주세요.");
          return;
        }
      }
      const reason = invalid(valid, action === "publish");
      if (reason) {
        if (!valid.payload.title || !valid.payload.caption) toggleBanner(true);
        setError(reason);
        return;
      }
      if (
        action === "publish" &&
        !window.confirm(
          `${valid.starts}부터 ${valid.ends}까지 ‘${valid.payload.name}’ 설문을 게시할까요? 게시 후에는 내용과 기간이 잠깁니다.`,
        )
      )
        return;
      const source = copy ? { copy_from: record?.id } : record ? { id: record.id, revision: record.revision } : {};
      change = { ...valid, ...source, action };
    }
    submitting.current = true;
    setBusy(true);
    setError("");
    try {
      await save(change);
    } catch (err) {
      setError(errorText(err));
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  }
  return (
    <div className={s.columns}>
      <div className={s.card}>
        <div className={s.row}>
          <h3>
            {interest ? "퀵 팝업" : "홈 배너"} {locked ? "" : record && !copy ? "수정" : "만들기"}
          </h3>
          <div className={s.tools}>
            <span className={s.badge}>{copy ? "새 버전" : `v${record?.version ?? 1}`}</span>
            <span className={s.state}>{locked && record ? stateOf(record) : "초안"}</span>
          </div>
        </div>
        <fieldset disabled={busy || locked} className={s.form}>
          <label>
            캠페인 이름
            <input
              maxLength={45}
              placeholder="예) 겨울방학 혜택 수요 조사"
              value={payload.name}
              onChange={(e) => patch({ name: e.target.value })}
            />
          </label>
          <div className={s.pair}>
            <label>
              시작일
              <input type="date" value={draft.starts} onChange={(e) => set({ starts: e.target.value })} />
            </label>
            <label>
              종료일
              <input
                type="date"
                min={draft.starts}
                value={draft.ends}
                onChange={(e) => set({ ends: e.target.value })}
              />
            </label>
          </div>
          {!interest && (
            <details className={s.drawer} open={showBanner} onToggle={(e) => toggleBanner(e.currentTarget.open)}>
              <summary>배너 문구와 이미지</summary>
              <div className={s.form}>
                <label>
                  배너 제목
                  <input
                    value={payload.title}
                    maxLength={26}
                    placeholder="이번 방학, 어떤 혜택이 필요하세요?"
                    onChange={(e) => patch({ title: e.target.value })}
                  />
                </label>
                <div className={s.pair}>
                  <label>
                    버튼 문구
                    <input
                      value={payload.caption}
                      maxLength={12}
                      placeholder="혜택 고르기"
                      onChange={(e) => patch({ caption: e.target.value })}
                    />
                  </label>
                  <label>
                    앱 이미지
                    <select
                      value={payload.art}
                      onChange={(e) => patch({ art: e.target.value as typeof payload.art })}
                    >
                      {Object.entries(artNames).map(([key, label]) => (
                        <option key={key} value={key}>
                          {label}
                        </option>
                      ))}
                    </select>
                  </label>
                </div>
              </div>
            </details>
          )}
          {questions.map((q, i) => (
            <div className={s.form} key={i}>
              <label>
                질문 {i + 1} · 하나만 선택
                <input
                  maxLength={45}
                  placeholder="어떤 혜택이 필요하세요?"
                  value={q.text}
                  onChange={(e) => question(i, { text: e.target.value })}
                />
              </label>
              <div className={s.form}>
                <span>선택지</span>
                <div className={s.pair}>
                  {q.options.map((o, j) => (
                    <input
                      key={j}
                      aria-label={`질문 ${i + 1} 선택지 ${j + 1}`}
                      value={o}
                      placeholder={`선택지 ${j + 1}`}
                      maxLength={16}
                      onChange={(e) =>
                        question(i, { options: q.options.map((v, k) => (j === k ? e.target.value : v)) })
                      }
                    />
                  ))}
                </div>
              </div>
              {!interest && (depths[i] < 3 || q.next.some((n) => n != null)) && (
                <details className={s.drawer}>
                  <summary>선택지별 후속 질문 · {q.next.filter((n) => n != null).length}개 연결</summary>
                  <div className={s.form}>
                    {q.options.map((o, j) => (
                      <label key={j}>
                        {o || `선택지 ${j + 1}`}
                        <select
                          aria-label={`질문 ${i + 1} 선택지 ${j + 1}의 다음 문항`}
                          value={q.next[j] ?? ""}
                          onChange={(e) => {
                            const value = e.target.value;
                            if (value === "add") {
                              add(i, j);
                              return;
                            }
                            question(i, {
                              next: q.next.map((n, k) => (j === k ? (value === "" ? null : Number(value)) : n)),
                            });
                          }}
                        >
                          <option value="">응답 제출</option>
                          {questions.map(
                            (item, k) =>
                              k > i && (
                                <option key={k} value={k}>
                                  {k + 1}. {item.text || "새 질문"}
                                </option>
                              ),
                          )}
                          {questions.length < 21 && depths[i] < 3 && <option value="add">후속 질문 추가</option>}
                        </select>
                      </label>
                    ))}
                  </div>
                </details>
              )}
              {i > 0 && (
                <button
                  className={s.outline}
                  onClick={() => {
                    if (window.confirm("이 질문과 이 질문에만 연결된 후속 질문을 삭제할까요?"))
                      patch({ questions: withoutBranch(questions, i) });
                  }}
                >
                  질문 {i + 1} 삭제
                </button>
              )}
            </div>
          ))}
          {interest && (
            <div className={s.setting}>
              <ProgramSearch
                value={interest.program_id}
                locked={locked}
                onChange={(program_id) => patch({ interest: { ...interest, program_id } })}
              />
              <details className={s.drawer}>
                <summary>
                  노출 조건 · 최근 {interest.days}일 중 {interest.min_days}일 이상 관심
                </summary>
                <div className={s.form}>
                  {(
                    [
                      ["days", "관심 기간 (2~90일)"],
                      ["min_days", "최소 활동 일수 (2일 이상)"],
                      ["gap_days", "팝업 간격 (1~365일)"],
                    ] as const
                  ).map(([k, title]) => (
                    <label key={k}>
                      {title}
                      <input
                        type="number"
                        min={k === "gap_days" ? 1 : 2}
                        max={k === "gap_days" ? 365 : k === "days" ? 90 : interest.days}
                        value={interest[k] || ""}
                        onChange={(e) => patch({ interest: { ...interest, [k]: Number(e.target.value) } })}
                      />
                    </label>
                  ))}
                </div>
              </details>
              {!canTarget && !locked && <p className={s.note}>퀵 팝업은 현재 초안 저장과 미리보기만 가능해요.</p>}
            </div>
          )}
        </fieldset>
        {error && (
          <p role="alert" className={s.error}>
            {error}
          </p>
        )}
        <div className={s.actions}>
          {locked && record ? (
            <>
              {stateOf(record) !== "종료" && (
                <button className={s.danger} disabled={busy} onClick={() => confirm(record)}>
                  {removeLabel(record)}
                </button>
              )}
              <button
                className={s.primary}
                disabled={busy}
                onClick={() => {
                  setCopy(true);
                  set(draftFor(record, true));
                }}
              >
                새 버전 만들기
              </button>
            </>
          ) : (
            <>
              {record && !copy && (
                <button className={s.danger} disabled={busy} onClick={() => confirm(record)}>
                  초안 삭제
                </button>
              )}
              <button
                className={interest && !canTarget ? s.primary : s.outline}
                disabled={busy}
                onClick={() => commit("draft")}
              >
                초안 저장
              </button>
              {(!interest || canTarget) && (
                <button className={s.primary} disabled={busy} onClick={() => commit("publish")}>
                  {draft.starts > kst() ? "게시 예약" : "게시하기"}
                </button>
              )}
            </>
          )}
        </div>
      </div>
      <Preview key={JSON.stringify(questions.map((q) => q.next))} draft={draft} />
    </div>
  );
}

function Preview({ draft }: { draft: SurveyDraft }) {
  const { title, caption, art, questions, interest } = draft.payload;
  const [path, go] = useState<(number | null)[]>([0]);
  const index = path[path.length - 1];
  const q = index == null ? null : questions[index];
  return (
    <aside className={s.stack}>
      <div className={s.card}>
        <div className={s.row}>
          <h3>미리보기</h3>
          <span className={s.badge}>{interest ? "퀵 팝업" : "홈 배너"}</span>
        </div>
        {!interest && (
          <div className={s.banner}>
            <div>
              <span>{questions.length === 1 ? "한 문항 설문" : "빠른 설문"}</span>
              <strong>{title || "배너 제목"}</strong>
              <small>{caption || "버튼 문구"}</small>
            </div>
            <Image unoptimized src={`/survey/${art}.webp`} width={82} height={82} alt={artNames[art]} />
          </div>
        )}
        <div className={interest ? s.shade : undefined}>
          <div className={s.example}>
            {q ? (
              <>
                {interest && <small className={s.green}>한 번만 골라 주세요</small>}
                <strong>{q.text || "질문을 입력해 주세요"}</strong>
                {interest && <p className={s.note}>하나를 누르면 바로 답변이 전송돼요.</p>}
                {q.options.map((o, j) => (
                  <button key={j} onClick={() => go([...path, q.next[j]])}>
                    {o || `선택지 ${j + 1}`}
                  </button>
                ))}
              </>
            ) : (
              <strong>답변해 주셔서 고마워요</strong>
            )}
            {path.length > 1 && (
              <div className={s.tools}>
                <button className={s.outline} onClick={() => go(path.slice(0, -1))}>
                  이전
                </button>
                <button className={s.outline} onClick={() => go([0])}>
                  처음부터
                </button>
              </div>
            )}
            {interest && q && <span className={s.later}>지금은 건너뛰기</span>}
          </div>
        </div>
        <p className={s.note}>미리보기에서 고른 답변은 저장되지 않아요.</p>
      </div>
    </aside>
  );
}
