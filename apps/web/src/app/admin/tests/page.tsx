"use client";
import { useEffect, useRef, useState } from "react";
import { loadSession } from "@/lib/session";

export default function TeamTests() {
  const board = useRef<HTMLIFrameElement>(null);
  const [generation, setGeneration] = useState(0);
  useEffect(() => {
    let active = true;
    async function receive(event: MessageEvent) {
      if (
        event.origin !== location.origin ||
        event.source !== board.current?.contentWindow ||
        event.data !== "mazimi-qa-session"
      )
        return;
      const state = await loadSession();
      if (!active) return;
      if (state.status === "authenticated" && state.user.role === "admin") setGeneration((n) => n + 1);
      else location.reload();
    }
    window.addEventListener("message", receive);
    return () => {
      active = false;
      window.removeEventListener("message", receive);
    };
  }, []);
  return (
    <iframe
      className="block w-full border-0"
      style={{ height: "calc(100dvh - 3.5rem)" }}
      key={generation}
      ref={board}
      title="앱 테스트"
      allow="clipboard-write 'self'"
      src="/bff/team/board"
    />
  );
}
