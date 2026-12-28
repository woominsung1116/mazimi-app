import importlib.util
import unittest
from datetime import datetime, timezone
from pathlib import Path

spec = importlib.util.spec_from_file_location("cost_guard", Path(__file__).with_name("cost-guard.py"))
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)
VM = {"ocpus": 4, "memoryInGBs": 24}


def product(*prices):
    return {"items": [{"currencyCodeLocalizations": [{"prices": [
        {"model": "PAY_AS_YOU_GO", "value": v, "rangeMin": a, "rangeMax": b} for v, a, b in prices]}]}]}


class CostGuard(unittest.TestCase):
    def test_free_max(self):
        self.assertEqual(g.free_max(product((0, 0, 3000), (0.01, 3000, 10**15))), 3000)
        self.assertEqual(g.free_max(product((0.01, 0, 10**15))), 0)
        with self.assertRaises(ValueError):
            g.free_max(product())

    def test_current_tier_never_stops(self):
        for day in (1, 15, 31):
            now = datetime(2027, 1, day, 23, 59, tzinfo=timezone.utc)
            self.assertEqual(g.price_reasons(now, VM, {"ocpus": 3000, "memoryInGBs": 18000}), [])

    def test_halved_tier_stops_before_the_limit(self):
        free = {"ocpus": 1500, "memoryInGBs": 9000}
        self.assertEqual(g.price_reasons(datetime(2027, 1, 15, tzinfo=timezone.utc), VM, free), [])
        now = datetime(2027, 1, 16, 12, tzinfo=timezone.utc)
        self.assertEqual(len(g.price_reasons(now, VM, free)), 2)
        self.assertLess(VM["ocpus"] * g.month_hours(now), 1500)
        self.assertEqual(g.price_reasons(now, {"ocpus": 2, "memoryInGBs": 12}, free), [])

    def test_no_free_tier_stops_at_once(self):
        now = datetime(2027, 1, 1, tzinfo=timezone.utc)
        self.assertEqual(len(g.price_reasons(now, VM, {"ocpus": 0, "memoryInGBs": 0})), 2)

    def test_egress_survives_reboot_and_resets_monthly(self):
        s = {}
        self.assertEqual(g.count_egress(s, "2026-12", 100), 100)
        self.assertEqual(g.count_egress(s, "2026-12", 150), 150)
        self.assertEqual(g.count_egress(s, "2026-12", 30), 180)
        self.assertEqual(g.count_egress(s, "2027-01", 50), 20)

    def test_needs_two_strikes_in_a_row(self):
        s = {}
        self.assertFalse(g.add_strike(s, ["x"]))
        self.assertFalse(g.add_strike(s, []))
        self.assertFalse(g.add_strike(s, ["x"]))
        self.assertTrue(g.add_strike(s, ["x"]))


if __name__ == "__main__":
    unittest.main()
