import { mkdtempSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { randomBytes } from "node:crypto";
import { task, check, Problem } from "./repository.mjs";
import { stage, imageName } from "./prepare.mjs";
import { validFiles } from "./scope.mjs";

export async function verify(draft, signal, run = task) {
  const {
    key,
    width,
    nn,
    base: { mobile: tree },
    files,
  } = draft;
  check(validFiles(key, files));
  const image = imageName(tree);
  const name = "mazimi-review-" + randomBytes(8).toString("hex");
  let created = false;
  try {
    await run("docker", ["info", "--format", "{{.ServerVersion}}"], { signal, timeout: 10000 });
    const installed = await run("docker", ["image", "inspect", image, "--format", "{{.Id}}"], {
      signal,
    }).catch(() => "");
    if (!installed) {
      const dir = mkdtempSync(join(tmpdir(), "mazimi-build-"));
      try {
        await stage(dir, tree);
        await run("docker", ["build", "--build-arg", "TREE=" + tree, "-t", image, "."], {
          cwd: dir,
          signal,
          timeout: 720000,
        });
      } finally {
        rmSync(dir, { recursive: true, force: true });
      }
    }
    const input = JSON.stringify({ key, width, nn, files, tree });
    created = true;
    const output = await run(
      "docker",
      [
        "run",
        "--name",
        name,
        "--rm",
        "--pull=never",
        "-i",
        "--network",
        "none",
        "--init",
        "--user",
        "node",
        "--shm-size=240m",
        "--cpus=3",
        "--memory=3500m",
        "--pids-limit=240",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges=true",
        "--tmpfs",
        "/tmp:rw,nodev,nosuid,size=900m,mode=1777",
        "--tmpfs",
        "/srv/apps/mobile/.expo:rw,nodev,nosuid,size=96m,mode=1777",
        image,
      ],
      { input, signal, timeout: 440000, max: 4 * 1024 * 1024 },
    );
    created = false;
    const result = JSON.parse(output);
    check(["failed", "passed"].includes(result.status));
    if (result.image) check(/^iVBORw0KGgo[A-Za-z0-9+/=]+$/.test(result.image));
    if (result.status === "passed")
      check(
        result.frame === nn && result.image && Number.isInteger(result.steps) && result.steps > 0,
        "같은 단계의 수정 후 화면을 확인하지 못했어요.",
      );
    return result;
  } catch (e) {
    if (created) await run("docker", ["stop", "--timeout", "2", name], { timeout: 6000 }).catch(() => {});
    if (signal?.aborted) throw new Problem("검사를 중지했어요.");
    if (e instanceof Problem) throw e;
    throw new Problem("미리보기를 준비할 수 없어요. Docker 실행 상태와 남은 용량을 확인해 주세요.");
  }
}
