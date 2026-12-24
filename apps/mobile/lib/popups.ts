import { useEffect, useState } from "react";

// One pop-up at a time for those that open by themselves (이어 신청, the push
// notice, the interest survey, the AI consent). iOS shows no second Modal
// while one is up, is closing or is about to open. Every Modal of the app is
// counted by components/Modal.tsx.

/** How long an opening or closing pop-up may take to be drawn. */
export const popups = { gapMs: 500 };

let up = 0;
let freeAt = 0;
const waiting = new Set<() => void>();

/** Counts a pop-up that is up; the returned function ends it. */
export function popupOpened(): () => void {
  up++;
  let open = true;
  return () => {
    if (!open) return;
    open = false;
    up--;
    freeAt = Date.now() + popups.gapMs;
    for (const check of [...waiting]) check();
  };
}

/** Runs `open` once, now or as soon as no pop-up is up. The returned function gives the turn up. */
export function whenNoPopup(open: () => void): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const check = () => {
    clearTimeout(timer);
    if (up) return; // checked again when it closes
    const wait = freeAt - Date.now();
    if (wait > 0) { timer = setTimeout(check, wait); return; }
    waiting.delete(check);
    freeAt = Date.now() + popups.gapMs;
    open();
  };
  waiting.add(check);
  check();
  return () => { clearTimeout(timer); waiting.delete(check); };
}

/** For a pop-up that opens by itself: true once it is wanted and its turn has come. */
export function usePopupTurn(wanted: boolean): boolean {
  const [turn, setTurn] = useState(false);
  useEffect(() => {
    if (!wanted) return;
    const cancel = whenNoPopup(() => setTurn(true));
    return () => { cancel(); setTurn(false); };
  }, [wanted]);
  return wanted && turn;
}
