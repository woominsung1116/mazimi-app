"use client";

import { useEffect, useState } from "react";
import type { SurveyChange } from "@/lib/api";
import s from "./survey.module.css";

type Status = { live: boolean; failed: boolean; pending: number; node?: string };
type Retry = SurveyChange & { id: string; revision: number };

async function post(action: "status" | "campaign", data: object = {}) {
  const result = await fetch("/bff/team/figma/" + action, {
    method: "POST",
    credentials: "same-origin",
    cache: "no-store",
    headers: { "Content-Type": "application/json", "X-Mazimi-CSRF": "1" },
    body: JSON.stringify(data),
    signal: AbortSignal.timeout(7000),
  });
  if (!result.ok) throw Error();
  return result.json();
}

export default function CampaignSync({
  retry,
  onRetry,
  revision,
}: {
  retry?: Retry;
  onRetry: () => void;
  revision: number;
}) {
  const [status, update] = useState<Status>();
  const [busy, wait] = useState(false);
  useEffect(() => {
    let active = true;
    let timer: number;
    async function check() {
      let delay = 30000;
      if (document.visibilityState !== "hidden") {
        try {
          const next: Status = await post("status");
          if (!active) return;
          update(next);
          if (next.pending || !next.live) delay = 6500;
        } catch {
          if (active) update(undefined);
        }
      }
      if (active) timer = window.setTimeout(check, delay);
    }
    void check();
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [revision, retry]);
  async function resend() {
    if (!retry || busy) return;
    wait(true);
    try {
      const status = await post(
        "campaign",
        "payload" in retry
          ? {
              id: retry.id,
              revision: retry.revision,
              state: retry.action === "draft" ? "draft" : "published",
              title: retry.payload.title,
              caption: retry.payload.caption,
              art: retry.payload.art,
              surface: retry.payload.interest ? "interest" : "home",
              questions: retry.payload.questions,
            }
          : { id: retry.id, revision: retry.revision, state: retry.action === "discard" ? "discarded" : "ended" },
      );
      if (status.status === "queued") onRetry();
    } catch {
      /* Keep the retry button. The campaign itself is already saved. */
    } finally {
      wait(false);
    }
  }
  const node = status?.node || "346:1420";
  const label = !status
    ? "피그마 열기"
    : status.failed || !status.live
      ? "피그마 대기 중"
      : status.pending
        ? "피그마 반영 중"
        : "피그마 연결됨";
  return (
    <div className={s.tools}>
      {retry && (
        <button className={s.danger} disabled={busy} onClick={resend}>
          피그마 전송 다시 시도
        </button>
      )}
      <a
        href={"https://www.figma.com/design/ZRSB1RNlOKD7arLZUOL9OU/Mazimi?node-id=" + node.replace(":", "-")}
        className={s.syncLink}
        target="_blank"
        rel="noreferrer"
        title="공용 피그마 미리보기 열기"
      >
        {status?.live && !status.failed && <span className={s.dot} />}
        {label}
      </a>
    </div>
  );
}
