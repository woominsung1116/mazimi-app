"""Use the pinned mobile-agent-testers reader on local, synthetic evidence."""
import hashlib
import json
import os
from pathlib import Path
import sys

ROOT = Path(os.environ["MAT_ROOT"]).resolve()
# pierridotite/mobile-agent-testers @ ad04f686d8f77e7829456315e48384cc8690d796
PINNED = {
    "scripts/dashboard.py": "2e6033c7f0e1cfc3a87bb96b664f96a574f602149fd7e654b09ea0f9e27fb34b",
    "scripts/ecr_trace.py": "b62429e66581e6e10678872397006558749067907e0077835850b6f1f2098996",
    "LICENSE": "81e82d595666a63f321b6d407a674942c90d1046a7156104b8d30168d1d92870",
}


def read_evidence(path):
    for file, expected in PINNED.items():
        if hashlib.sha256((ROOT / file).read_bytes()).hexdigest() != expected:
            raise ValueError("tester version")
    sys.path.insert(0, str(ROOT / "scripts"))
    from dashboard import check_trace, load_run

    run = load_run([path])
    output = {}
    for case in run["personas"]:
        trace = case["trace"]
        frames = case["screens"]
        if check_trace(trace) or case["key"] != trace["id"]:
            raise ValueError("trace")
        keys = [step["evidence"]["screen"] for step in trace["steps"]]
        if sorted(frames) != keys or trace["evidence"]["lastScreen"] != keys[-1]:
            raise ValueError("screen order")
        groups = []
        for key in keys:
            frame = frames[key]
            # Even a failed step can leave a blank screenshot. It never qualifies as passed.
            if not frame["elements"] and trace["steps"][len(groups)]["success"]:
                raise ValueError("blank capture")
            groups.append(frame["group"])
        output[case["key"]] = groups
    return output


if __name__ == "__main__":
    print(json.dumps(read_evidence(Path(sys.argv[1]).resolve())))
