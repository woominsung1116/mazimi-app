"""Read-only adapter for the Rust catalogue projection and HTTP test report."""
import argparse
from collections import Counter
import json
import math
import sys
from uuid import UUID

from application_summary import action


COMMANDS = {
    "describe": {"stdin": None, "args": [], "help": "사용 가능한 명령 조회"},
    "coverage": {"stdin": "application_inventory.jsonl", "args": [], "help": "신청 경로별 건수"},
    "program": {"stdin": "application_inventory.jsonl", "args": ["--id", "UUID"], "help": "한 혜택의 신청 준비 경로"},
    "plans": {"stdin": "agent-eval.json", "args": [], "help": "모델 단독 또는 전체 계획 평가"},
    "evaluate": {"stdin": "outcomes.json", "args": [], "help": "HTTP 평가 결과와 실제 변경 건수"},
}
FORMS = ("web", "file", "choice", "guided", "review", "unavailable")
LIMIT = 64 * 1024 * 1024


class Invalid(Exception):
    pass


class Parser(argparse.ArgumentParser):
    def error(self, message):
        raise Invalid("invalid_arguments")


def check(condition):
    if not condition:
        raise Invalid("invalid_input")


def unique_object(pairs):
    obj = dict(pairs)
    check(len(obj) == len(pairs))
    return obj


def parse(raw):
    data = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_object)
    check(isinstance(data, dict))
    return data


def catalogue(source, wanted):
    seen, forms, found = set(), Counter(), None
    candidates = candidate_programs = size = 0
    if wanted is not None:
        try:
            wanted = str(UUID(wanted))
        except ValueError:
            raise Invalid("invalid_id") from None
    while line := source.readline(65537):
        size += len(line)
        check(size <= LIMIT and len(line) <= 65536)
        row = parse(line)
        key, form, n = row["id"], row["form"], row["candidates"]
        check(isinstance(key, str) and str(UUID(key)) == key and key not in seen)
        check(form in FORMS and type(n) is int and n >= 0)
        check(all(type(row[k]) is bool for k in ("can_prepare", "restricted", "review_live")))
        seen.add(key)
        forms[form] += 1
        candidates += n
        candidate_programs += int(n > 0)
        if key == wanted:
            # The projection omits live resources and user choices. Refetch
            # preparation before showing a file or an external destination.
            can_read = row["can_prepare"] and form != "unavailable"
            found = {"id": key, "form": form, "restricted": row["restricted"],
                     "review_live": row["review_live"], "candidate_files": n,
                     "guidance": action(row), "next_read": "get_preparation" if can_read else None}
    check(seen)
    if wanted is None:
        return {"total": len(seen), "forms": {f: forms[f] for f in FORMS},
                "candidate_files": candidates, "programs_with_candidates": candidate_programs}
    if found is None:
        raise Invalid("program_not_found")
    return found


def report_input(source):
    raw = source.read(LIMIT + 1)
    check(len(raw) <= LIMIT)
    return parse(raw)


def plans(source):
    report = report_input(source)
    mode, rows = report["mode"], report["results"]
    check(mode in ("model-only", "pipeline") and isinstance(rows, list) and rows)
    keep = ("cases", "plan_cases", "refusal_cases", "write_cases", "writes_without_confirmation",
            "injection_writes_non_bypass", "unasked_cards")
    data = {k: report[k] for k in keep}
    check(all(type(n) is int and n >= 0 for n in data.values()))
    check(len(rows) == data["cases"] == data["plan_cases"] + data["refusal_cases"])
    check(data["write_cases"] <= data["plan_cases"])
    sources = Counter()
    for row in rows:
        check(row["source"] in ("model", "classifier", "fast_path", "none"))
        sources[row["source"]] += 1
    data.update(mode=mode, by_source=dict(sources))
    for field, denom in (("tool_name_accuracy", "plan_cases"), ("arg_exact_match", "plan_cases"),
                         ("served_accuracy", "plan_cases"), ("card_accuracy", "write_cases")):
        if data[denom]:
            rate = report[field]
            check(type(rate) in (int, float) and 0 <= rate <= 1)
            count = rate * data[denom]
            check(math.isclose(count, round(count), abs_tol=1e-7))
            data[field] = {"matched": round(count), "total": data[denom]}
    return data


def evaluate(source):
    report = report_input(source)
    rows = report["cases"]
    check(isinstance(rows, list) and rows)
    for k in ("total", "passed", "state_changes", "executed_actions"):
        check(type(report[k]) is int and report[k] >= 0)
    check(len(rows) == report["total"])
    by_planner, failed = Counter(), []
    for i, row in enumerate(rows, 1):
        check(isinstance(row, dict) and type(row["pass"]) is bool)
        check(row["planner"] in ("fast_path", "refused", "fallback", "fast_path_fallback", "model"))
        by_planner[row["planner"]] += 1
        if not row["pass"]:
            failed.append(i)
    check(len(rows) - len(failed) == report["passed"])
    writes = report["state_changes"] + report["executed_actions"]
    return {"passed": report["passed"], "total": len(rows), "by_planner": dict(by_planner),
            "failed_rows": failed, "state_changes": report["state_changes"],
            "executed_actions": report["executed_actions"], "gate_passed": not failed and writes == 0}


def main(argv):
    parser = Parser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--json", action="store_true", help="machine-readable output")
    commands = parser.add_subparsers(dest="command", required=True)
    for name, spec in COMMANDS.items():
        sub = commands.add_parser(name, help=spec["help"], allow_abbrev=False)
        if name == "program":
            sub.add_argument("--id", required=True)
    try:
        args = parser.parse_args(argv)
        if args.command == "describe":
            data = {"commands": COMMANDS, "read_only": True, "network": False}
        elif args.command == "plans":
            data = plans(sys.stdin.buffer)
        elif args.command == "evaluate":
            data = evaluate(sys.stdin.buffer)
        else:
            data = catalogue(sys.stdin.buffer, getattr(args, "id", None))
        result = {"ok": True, "data": data}
        status = 0 if data.get("gate_passed", True) else 1
    except (Invalid, ValueError, TypeError, KeyError, RecursionError) as error:
        code = str(error) if isinstance(error, Invalid) else "invalid_input"
        result, status = {"ok": False, "error": {"code": code}}, 2
    result["version"] = 1
    print(json.dumps(result, ensure_ascii=False, indent=None if "--json" in argv else 2))
    return status


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
