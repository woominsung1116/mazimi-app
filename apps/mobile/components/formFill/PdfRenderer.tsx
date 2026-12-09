import React, { useEffect, useRef, useState } from 'react';
import { View } from 'react-native';
import WebView, { type WebViewMessageEvent } from 'react-native-webview';
import { pdfjsCMap, pdfjsScripts } from './pdfjsAssets';

export interface RenderedPage { uri: string; width: number; height: number }

/*
 * Off-screen page renderer: pdf.js in a sandboxed WebView turns each page
 * into a JPEG data URL. pdf.js and its character maps ship with the app
 * (pdfjsAssets.ts) and are inlined into the page; the page's CSP allows no
 * network request at all. The PDF bytes are posted in-process and never leave
 * the device. A password-protected PDF asks the app (onPassword); the password
 * is passed to pdf.js for this render only.
 */
const CSP = "default-src 'none'; script-src 'unsafe-inline'; img-src data: blob:; style-src 'unsafe-inline'; font-src data: blob:; worker-src blob:; form-action 'none'; base-uri 'none'";
/** Inline script text must not close its own <script> element. */
const inline = (source: string) => source.replace(/<\/(script)/gi, '<\\/$1');
const page = (main: string, worker: string) => `<!doctype html><html><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="${CSP}">
<script>${inline(worker)}</script>
<script>${inline(main)}</script>
</head><body><script>
const post = m => window.ReactNativeWebView.postMessage(JSON.stringify(m));
// Character maps come from the app (bundled files), never from the network.
const cmapWaits = new Map(); let cmapSeq = 0;
class AppCMapReader {
  constructor() {}
  fetch({ name }) {
    return new Promise((resolve, reject) => {
      const id = ++cmapSeq; cmapWaits.set(id, { resolve, reject });
      post({ type: 'cmap', id, name });
    });
  }
}
let answerPassword = null, cancelPassword = null;
async function render(job, b64, width) {
  try {
    const bin = atob(b64); const data = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) data[i] = bin.charCodeAt(i);
    const task = pdfjsLib.getDocument({ data, isEvalSupported: false, enableXfa: false, CMapReaderFactory: AppCMapReader, useWorkerFetch: false, stopAtErrors: false });
    task.onPassword = (update, reason) => {
      answerPassword = update;
      cancelPassword = () => { task.destroy(); post({ type: 'error', job, message: 'password_cancelled' }); };
      post({ type: 'password', job, incorrect: reason === pdfjsLib.PasswordResponses.INCORRECT_PASSWORD });
    };
    const doc = await task.promise;
    answerPassword = null; cancelPassword = null;
    post({ type: 'count', job, count: doc.numPages });
    for (let i = 1; i <= doc.numPages; i++) {
      const page = await doc.getPage(i);
      const base = page.getViewport({ scale: 1 });
      const viewport = page.getViewport({ scale: width / base.width });
      const canvas = document.createElement('canvas');
      canvas.width = Math.round(viewport.width); canvas.height = Math.round(viewport.height);
      const ctx = canvas.getContext('2d'); ctx.fillStyle = '#fff'; ctx.fillRect(0, 0, canvas.width, canvas.height);
      await page.render({ canvasContext: ctx, viewport }).promise;
      post({ type: 'page', job, index: i - 1, uri: canvas.toDataURL('image/jpeg', 0.85), width: canvas.width, height: canvas.height });
      page.cleanup(); canvas.width = 0; canvas.height = 0;
    }
    await doc.destroy();
    post({ type: 'done', job });
  } catch (e) {
    if (e && e.name === 'PasswordException') return; // reported by onPassword or the cancel
    post({ type: 'error', job, message: String((e && e.name) || 'render_failed').slice(0, 80) });
  }
}
function onMessage(e) {
  let m; try { m = JSON.parse(e.data); } catch (_) { return; }
  if (m.type === 'render') render(m.job, m.data, m.width);
  else if (m.type === 'password') {
    const answer = answerPassword, cancel = cancelPassword; answerPassword = null; cancelPassword = null;
    if (typeof m.password === 'string' && answer) answer(m.password); else if (cancel) cancel();
  } else if (m.type === 'cmap') {
    const wait = cmapWaits.get(m.id); if (!wait) return; cmapWaits.delete(m.id);
    if (typeof m.data !== 'string') { wait.reject(new Error('cmap_unavailable')); return; }
    const bin = atob(m.data); const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
    wait.resolve({ cMapData: bytes, compressionType: pdfjsLib.CMapCompressionType.BINARY });
  }
}
window.addEventListener('message', onMessage); document.addEventListener('message', onMessage);
post(window.pdfjsLib ? { type: 'ready' } : { type: 'error', job: -1, message: 'renderer_unavailable' });
</script></body></html>`;

export interface RenderJob { id: number; base64: string }

/** Answer to a password request: the typed password, or null to stop (the caller then gets onError). */
export type PasswordAnswer = (password: string | null) => void;

/**
 * Renders `job` and reports every page; `onError` when the renderer is
 * unavailable or the PDF cannot be drawn. `onPassword` is asked for a
 * password-protected PDF (`incorrect`: the last one was wrong); without it the
 * render stops with an error.
 */
export default function PdfRenderer({ job, width, onPages, onError, onPassword }: { job: RenderJob | null; width: number; onPages: (jobId: number, pages: RenderedPage[]) => void; onError: (jobId: number, message: string) => void; onPassword?: (jobId: number, incorrect: boolean, answer: PasswordAnswer) => void }) {
  const ref = useRef<WebView>(null);
  const [html, setHtml] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  const pages = useRef<RenderedPage[]>([]);
  const sent = useRef<number | null>(null);
  useEffect(() => {
    let live = true;
    pdfjsScripts().then(({ main, worker }) => { if (live) setHtml(page(main, worker)); }, () => { if (live) onError(-1, 'renderer_unavailable'); });
    return () => { live = false; };
    // Read once per mount; onError is the caller's fallback.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => {
    if (!ready || !job || sent.current === job.id) return;
    sent.current = job.id; pages.current = [];
    ref.current?.postMessage(JSON.stringify({ type: 'render', job: job.id, data: job.base64, width: Math.round(Math.min(1400, Math.max(600, width * 2))) }));
  }, [ready, job, width]);
  function onMessage(event: WebViewMessageEvent) {
    let message: { type: string; job?: number; index?: number; uri?: string; width?: number; height?: number; message?: string; id?: number; name?: string; incorrect?: boolean };
    try { message = JSON.parse(event.nativeEvent.data); } catch { return; }
    if (message.type === 'ready') { setReady(true); return; }
    if (message.type === 'cmap') {
      const id = message.id;
      if (!Number.isInteger(id)) return;
      pdfjsCMap(message.name).catch(() => null).then(data => ref.current?.postMessage(JSON.stringify({ type: 'cmap', id, data })));
      return;
    }
    if (message.type === 'error') { onError(message.job ?? -1, message.message ?? 'render_failed'); return; }
    if (!job || message.job !== job.id) return; // a newer job replaced this one
    if (message.type === 'password') {
      // The password goes to pdf.js for this render only; it is never kept or logged.
      const answer: PasswordAnswer = password => ref.current?.postMessage(JSON.stringify({ type: 'password', password }));
      if (onPassword) onPassword(job.id, message.incorrect === true, answer); else answer(null);
      return;
    }
    const dim = (v: unknown) => typeof v === 'number' && Number.isFinite(v) ? Math.min(4000, Math.max(1, v)) : 1;
    if (message.type === 'page' && typeof message.uri === 'string' && message.uri.startsWith('data:image/jpeg;base64,') && Number.isInteger(message.index) && message.index! >= 0 && message.index! < 50) {
      pages.current[message.index!] = { uri: message.uri, width: dim(message.width), height: dim(message.height) };
    } else if (message.type === 'done' && sent.current === job.id) {
      // One delivery per job; a duplicate 'done' must not replace pages with [].
      sent.current = -job.id; onPages(job.id, Array.from(pages.current)); pages.current = [];
    }
  }
  if (!html) return null;
  return <View pointerEvents="none" style={{ position: 'absolute', width: 1, height: 1, opacity: 0, overflow: 'hidden' }}>
    <WebView ref={ref} source={{ html }} originWhitelist={['*']} onMessage={onMessage}
      onShouldStartLoadWithRequest={request => request.url === 'about:blank'}
      onError={() => onError(-1, 'renderer_unavailable')}
      javaScriptEnabled allowFileAccess={false} allowFileAccessFromFileURLs={false} allowUniversalAccessFromFileURLs={false}
      incognito setSupportMultipleWindows={false} cacheEnabled={false} style={{ width: 1, height: 1 }} />
  </View>;
}
