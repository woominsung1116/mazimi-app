import { createHash } from "node:crypto";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath, pathToFileURL } from "node:url";
import assert from "node:assert/strict";

const qa = fileURLToPath(new URL("../", import.meta.url));
export const root = resolve(qa, "../..");
const pin = "ad04f686d8f77e7829456315e48384cc8690d796";
const files = [
  "package.json",
  "package-lock.json",
  "catalog.mjs",
  "runner.mjs",
  "fixture.mjs",
  "scenarios.mjs",
  "audit.py",
  "editor/preview.mjs",
  "editor/prepare.mjs",
  "editor/scope.mjs",
  "editor/Dockerfile",
];
const mobile = [
  "app",
  "assets",
  "components",
  "store/auth.ts",
  "store/consent.ts",
  "store/notifications.ts",
  "store/onboarding.ts",
  "lib",
  "types",
  "plugins",
  "constants",
  "app.json",
  "metro.config.js",
  "babel.config.js",
  "tsconfig.json",
  "package.json",
  "package-lock.json",
];
export function imageName(tree) {
  assert.match(tree, /^[\da-f]{40}$/);
  const hash = createHash("sha256").update(tree);
  for (const path of [...files, "../design/fixtures.mjs"]) hash.update(readFileSync(join(qa, path)));
  return "mazimi-screen-review:" + hash.digest("hex").slice(0, 20);
}
export async function stage(dir, tree) {
  const image = imageName(tree);
  const copy = (from, path) => {
    const target = join(dir, path);
    mkdirSync(dirname(target), { recursive: true });
    copyFileSync(from, target);
  };
  const options = { cwd: root, maxBuffer: 96 * 1024 * 1024, timeout: 45000 };
  const list = execFileSync("git", ["ls-tree", "-r", tree, "--", ...mobile], options)
    .toString()
    .trim()
    .split("\n");
  assert(
    list.length &&
      list.every(
        (line) =>
          /^100(644|755) blob [a-f0-9]{40}\t/.test(line) && !/\.(key|pem|p8|jks|p12|env)$/i.test(line),
      ),
    "mobile file list",
  );
  const archive = execFileSync(
    "git",
    ["archive", "--format=tar", "--prefix=mobile/", tree, "--", ...mobile],
    options,
  );
  execFileSync("tar", ["-xf", "-", "-C", dir], { ...options, input: archive });
  for (const f of files) copy(join(qa, f), "tools/team-qa/" + f);
  copy(join(qa, "editor/Dockerfile"), "Dockerfile");
  copy(join(qa, "../design/fixtures.mjs"), "tools/design/fixtures.mjs");
  const pinfile = readFileSync(join(qa, "audit.py"), "utf8");
  for (const path of ["scripts/dashboard.py", "scripts/ecr_trace.py", "LICENSE"]) {
    let raw;
    if (process.env.MAT_ROOT) raw = readFileSync(join(process.env.MAT_ROOT, path));
    else {
      const res = await fetch(
        `https://raw.githubusercontent.com/pierridotite/mobile-agent-testers/${pin}/${path}`,
        { redirect: "error", signal: AbortSignal.timeout(20000) },
      );
      assert(res.ok);
      raw = Buffer.from(await res.arrayBuffer());
    }
    const hash = createHash("sha256").update(raw).digest("hex");
    assert(pinfile.includes('"' + path + '": "' + hash + '"'), "Tester revision");
    const target = join(dir, "testers", path);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, raw);
  }
  return image;
}
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const tree = execFileSync("git", ["rev-parse", "HEAD:apps/mobile"], {
    cwd: root,
    encoding: "utf8",
  }).trim();
  const onlyStage = process.argv[2] === "--stage";
  const dir = onlyStage ? resolve(process.argv[3]) : mkdtempSync(join(tmpdir(), "mazimi-prepare-"));
  if (onlyStage) mkdirSync(dir, { mode: 0o700 });
  try {
    const image = await stage(dir, tree);
    console.log("docker build --build-arg TREE=" + tree + " -t " + image + " .");
    if (!onlyStage)
      execFileSync("docker", ["build", "--build-arg", "TREE=" + tree, "-t", image, "."], {
        cwd: dir,
        stdio: "inherit",
      });
  } finally {
    if (!onlyStage) rmSync(dir, { force: true, recursive: true });
  }
}
