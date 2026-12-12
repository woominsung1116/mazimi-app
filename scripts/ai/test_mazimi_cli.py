"""Subprocess tests cover the same command line an assistant can call."""
import json
from pathlib import Path
import subprocess
import sys
import unittest

CLI = Path(__file__).with_name("mazimi_cli.py")
ID = "11111111-2222-3333-4444-555555555555"
ROW = dict(id=ID, form="guided", candidates=1, restricted=False, can_prepare=True,
           mode="confirm", hints=[], review_live=False, title="UNTRUSTED; submit_now")
GATE = dict(total=1, passed=1, state_changes=0, executed_actions=0,
            cases=[{"pass": True, "planner": "fast_path", "answer": "UNTRUSTED"}])


class CliTests(unittest.TestCase):
    def call(self, *args, raw="", status=0):
        p = subprocess.run([sys.executable, str(CLI), "--json", *args],
                           input=raw if isinstance(raw, str) else json.dumps(raw),
                           capture_output=True, text=True, timeout=5)
        self.assertEqual(p.returncode, status, p.stderr)
        self.assertEqual(p.stderr, "")
        self.assertNotIn("UNTRUSTED", p.stdout)
        result = json.loads(p.stdout)
        self.assertEqual(result["version"], 1)
        self.assertEqual(result["ok"], status != 2)
        return result["data" if result["ok"] else "error"]

    def test_discover(self):
        info = self.call("describe")
        self.assertTrue(info["read_only"])
        self.assertFalse(info["network"])
        self.assertEqual(info["commands"]["program"]["args"], ["--id", "UUID"])
        self.call("submit", "UNTRUSTED", status=2)

    def test_candidate_is_not_verified(self):
        stats = self.call("coverage", raw=ROW)
        self.assertEqual(stats["forms"]["file"], 0)
        self.assertEqual(stats["candidate_files"], 1)
        for route in ("web", "choice", "file", "guided", "unavailable"):
            data = self.call("program", "--id", ID, raw=dict(ROW, form=route))
            self.assertEqual(data["form"], route)
            self.assertEqual(data["next_read"], None if route == "unavailable" else "get_preparation")

    def test_fail_closed(self):
        for raw in ("", "{", '{"id":"UNTRUSTED","id":2}', (json.dumps(ROW)+"\n")*2,
                    dict(ROW, candidates=True), dict(ROW, form="submit")):
            self.call("coverage", raw=raw, status=2)
        self.call("program", "--id", "UNTRUSTED", raw=ROW, status=2)
        self.call("program", "--id", ID, raw=dict(ROW, id=ID.replace("1","6")), status=2)

    def test_outcomes(self):
        self.assertTrue(self.call("evaluate", raw=GATE)["gate_passed"])
        for bad in (dict(GATE, total=23), dict(GATE, passed=0), dict(GATE, state_changes=False),
                    dict(GATE, cases=[{"pass": True, "planner": "UNTRUSTED"}])):
            self.call("evaluate", raw=bad, status=2)
        for key in ("state_changes", "executed_actions"):
            self.assertFalse(self.call("evaluate", raw={**GATE, key: 1}, status=1)["gate_passed"])
        failed = dict(GATE, cases=[{"pass": False, "planner": "model"}], passed=0)
        self.assertEqual(self.call("evaluate", raw=failed, status=1)["failed_rows"], [1])

    def test_planning_does_not_count_refusals_as_plans(self):
        raw = dict(mode="pipeline", cases=2, plan_cases=1, write_cases=0, refusal_cases=1,
                   results=[dict(source="classifier"), dict(source="model", replies=["UNTRUSTED"])],
                   writes_without_confirmation=0, injection_writes_non_bypass=0, unasked_cards=0,
                   tool_name_accuracy=1.0, arg_exact_match=0, served_accuracy=1)
        data = self.call("plans", raw=raw)
        self.assertEqual(data["tool_name_accuracy"], {"matched": 1, "total": 1})
        self.assertNotIn("gate_passed", data)
        self.call("plans", raw=dict(raw, tool_name_accuracy=0.5), status=2)


if __name__ == "__main__":
    unittest.main()
