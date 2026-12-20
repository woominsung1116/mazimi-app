import { spawn } from "node:child_process";
import { createInterface } from "node:readline";

// Codex is used only as the registered MCP client. No prompt, model turn,
// shell tool or network-facing app-server listener is created.
const permitted = new Set(["whoami", "get_metadata", "get_screenshot", "use_figma", "upload_assets"]);
export class CanvasClient {
  constructor() {
    this.process = spawn("codex", ["app-server", "--listen", "stdio://"], {
      stdio: ["pipe", "pipe", "ignore"],
    });
    this.sequence = 0;
    this.waiters = new Map();
    this.process.stdin.on("error", () => this.close());
    this.process.once("error", () => this.close());
    this.process.once("exit", () => this.close());
    createInterface({ input: this.process.stdout }).on("line", (line) => {
      let m;
      try {
        m = JSON.parse(line);
      } catch {
        return;
      }
      if (m.method) {
        if (m.id !== undefined)
          this.send({ id: m.id, error: { code: -32601, message: "Unsupported request" } });
        return;
      }
      const entry = this.waiters.get(m.id);
      if (!entry) return;
      this.waiters.delete(m.id);
      clearTimeout(entry.timer);
      if (m.error) entry.reject(Error("MCP request failed"));
      else entry.resolve(m.result);
    });
  }
  send(d) {
    if (!this.closed) this.process.stdin.write(JSON.stringify(d) + "\n");
  }
  request(method, params, timeout = 45000) {
    return new Promise((resolve, reject) => {
      if (this.closed || this.waiters.size >= 4) return reject(Error("MCP unavailable"));
      const id = ++this.sequence;
      const timer = setTimeout(() => {
        this.waiters.delete(id);
        reject(Error("MCP timed out"));
      }, timeout);
      this.waiters.set(id, { resolve, reject, timer });
      this.send({ id, method, params });
    });
  }
  async start() {
    await this.request("initialize", {
      clientInfo: { name: "mazimi", title: "Mazimi", version: "1.0.0" },
      capabilities: { experimentalApi: true },
    });
    this.send({ method: "initialized" });
    const session = await this.request("thread/start", {
      ephemeral: true,
      sandbox: "read-only",
      cwd: process.cwd(),
    });
    this.threadId = session.thread.id;
    const list = await this.request("mcpServerStatus/list", {
      serverName: "figma",
      detail: "toolsAndAuthOnly",
      threadId: this.threadId,
    });
    const figma = list.data.find((e) => e.name === "figma");
    if (!figma || figma.authStatus === "notLoggedIn") throw Error("Figma sign-in required");
    this.tools = figma.tools;
    for (const name of ["use_figma", "upload_assets"])
      if (!this.tools[name]) throw Error("Design tools unavailable");
    for (const name of ["figma-use", "figma-generate-design"]) {
      const guide = await this.request("mcpServer/resource/read", {
        server: "figma",
        threadId: this.threadId,
        uri: "skill://figma/" + name + "/SKILL.md",
      });
      if (!guide.contents.some((c) => c.text?.length > 500)) throw Error("Design guidance unavailable");
    }
    return this.tools;
  }
  async tool(name, args) {
    if (!permitted.has(name) || !this.tools?.[name]) throw Error("Unsupported Figma operation");
    return this.request(
      "mcpServer/tool/call",
      { server: "figma", threadId: this.threadId, tool: name, arguments: args },
      105000,
    );
  }
  close() {
    if (this.closed) return;
    this.closed = true;
    for (const entry of this.waiters.values()) {
      clearTimeout(entry.timer);
      entry.reject(Error("MCP disconnected"));
    }
    this.waiters.clear();
    this.process.stdin.end();
    this.process.kill("SIGTERM");
  }
}
