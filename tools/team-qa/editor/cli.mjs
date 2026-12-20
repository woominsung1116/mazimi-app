import { execFile } from "node:child_process";
import { homedir } from "node:os";
import { check, commandEnv } from "./repository.mjs";

// Consume both streams locally. Codex reports status on stderr and Claude
// may include the account email in its JSON. Only return a fixed label.
export function authState(provider, code, output, error) {
  if (code === "ENOENT") return "install";
  if (typeof code !== "number") return "unknown";
  if (provider === "codex") {
    const text = (output + "\n" + error).trim();
    if (code !== 0) return /\bnot logged in\b/i.test(text) ? "signed_out" : "unknown";
    if (/^\s*logged in (?:using|with) ChatGPT\b/im.test(text)) return "connected";
    if (/\bAPI key\b/i.test(text)) return "other";
  }
  if (provider === "claude") {
    try {
      const data = JSON.parse(output);
      if (data.loggedIn === false) return "signed_out";
      if (code === 0 && data.loggedIn === true)
        return data.authMethod === "claude.ai" ? "connected" : "other";
    } catch {
      // A failed probe must never be reported as a successful login.
    }
  }
  return "unknown";
}

export async function cliStatus(provider, signal) {
  check(provider === "codex" || provider === "claude");
  const args = provider === "codex" ? ["login", "status"] : ["auth", "status", "--json"];
  return new Promise((resolve) => {
    execFile(
      provider,
      args,
      { cwd: homedir(), timeout: 7500, maxBuffer: 32768, signal, windowsHide: true, env: commandEnv(provider) },
      (error, stdout, stderr) => resolve(authState(provider, error ? error.code : 0, stdout, stderr)),
    ).stdin?.end();
  });
}

const states = new Set(["connected", "signed_out", "install", "other", "unknown"]);

// Reuse only simultaneous/closely spaced reads. Never cache proposals
// or login checks. No prompts or model calls are involved.
export function statusReader(probe) {
  let last;
  let generation = 0;
  return {
    reset() {
      last = null;
      generation++;
    },
    read() {
      if (last && Date.now() < last.until) return last.promise;
      const snapshot = generation;
      const status = async (name) => {
        try {
          const value = await probe(name);
          return states.has(value) ? value : "unknown";
        } catch {
          return "unknown";
        }
      };
      const promise = Promise.all([status("codex"), status("claude")]).then(([codex, claude]) => {
        if (generation === snapshot) last.until = Date.now() + 1200;
        return { codex, claude };
      });
      last = { promise, until: Date.now() + 9000 };
      return promise;
    },
  };
}
