#!/usr/bin/env python3
"""Keep the Oracle VM inside the free tier: cut egress before 10 TB, stop the VM on any cost.

Runs as root from mazimi-cost-guard.timer. Without COST_GUARD_ARMED=1 it only reports.
"""
import calendar
import json
import os
import subprocess
import sys
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path

STATE = Path(os.environ.get("STATE_DIRECTORY", "/var/lib/mazimi-cost-guard")) / "state.json"
ARMED = os.environ.get("COST_GUARD_ARMED") == "1"
EGRESS_LIMIT = 8 * 10**12
MARGIN_HOURS = 3
STRIKES = 2
PRICE_URL = "https://apexapps.oracle.com/pls/apex/cetools/api/v1/products/?partNumber={}&currencyCode=USD"
PARTS = {"ocpus": "B93297", "memoryInGBs": "B93298"}
TABLE = "mazimi_cost_guard"


def free_max(product):
    prices = product["items"][0]["currencyCodeLocalizations"][0]["prices"]
    payg = [p for p in prices if p["model"] == "PAY_AS_YOU_GO"]
    if not payg:
        raise ValueError("no pay-as-you-go price")
    return max((p["rangeMax"] for p in payg if p["value"] == 0 and p.get("rangeMin", 0) == 0), default=0)


def month_hours(now):
    start = now.replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    return (now - start).total_seconds() / 3600


def price_reasons(now, shape, free):
    """Reasons to stop before the free hours of this month run out."""
    hours = month_hours(now)
    full = calendar.monthrange(now.year, now.month)[1] * 24
    out = []
    for key, limit in free.items():
        if shape[key] * full > limit and shape[key] * (hours + MARGIN_HOURS) >= limit:
            out.append(f"{key}: {shape[key] * hours:.0f}h used, free limit {limit}")
    return out


def count_egress(state, month, counter):
    last = state.get("tx_last", 0)
    delta = counter - last if counter >= last else counter
    state["tx_total"] = delta + (state.get("tx_total", 0) if state.get("month", month) == month else 0)
    state["tx_last"], state["month"] = counter, month
    return state["tx_total"]


def add_strike(state, reasons):
    state["strikes"] = state.get("strikes", 0) + 1 if reasons else 0
    return state["strikes"] >= STRIKES


def rules(dev):
    return f"""table inet {TABLE} {{
  chain outgoing {{
    type filter hook output priority -10; policy accept;
    oifname != "{dev}" accept
    ip daddr 169.254.0.0/16 accept
    tcp sport 22 accept
    udp dport {{ 53, 67 }} accept
    meta skuid 0 tcp dport 443 accept
    drop
  }}
  chain forwarded {{
    type filter hook forward priority -10; policy accept;
    oifname "{dev}" drop
  }}
}}
"""


def nft(*args, text=None):
    return subprocess.run(["nft", *args], input=text, text=True, capture_output=True)


def set_egress_block(block, dev):
    exists = nft("list", "table", "inet", TABLE).returncode == 0
    if block and not exists:
        nft("-f", "-", text=rules(dev)).check_returncode()
        print("CUT egress until next month")
    elif not block and exists:
        nft("delete", "table", "inet", TABLE).check_returncode()
        print("egress restored")


def get_json(url, headers={}):
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=30) as r:
        return json.load(r)


def month_cost(signer, tenancy, now):
    import oci
    usage = oci.usage_api.UsageapiClient({"region": signer.region}, signer=signer)
    midnight = now.replace(hour=0, minute=0, second=0, microsecond=0)
    items = usage.request_summarized_usages(oci.usage_api.models.RequestSummarizedUsagesDetails(
        tenant_id=tenancy, granularity="DAILY", query_type="COST",
        time_usage_started=midnight.replace(day=1), time_usage_ended=midnight + timedelta(days=1))).data.items
    return sum(float(i.computed_amount or 0) for i in items)


def main():
    probe = "--check" in sys.argv
    now = datetime.now(timezone.utc)
    state = json.loads(STATE.read_text()) if STATE.exists() else {}
    dev = subprocess.check_output(["ip", "-j", "route", "get", "1.1.1.1"], text=True)
    dev = json.loads(dev)[0]["dev"]
    failed = False

    counter = int(Path(f"/sys/class/net/{dev}/statistics/tx_bytes").read_text())
    total = count_egress(state, f"{now:%Y-%m}", counter)
    over = total >= EGRESS_LIMIT
    print(f"armed={ARMED} egress={total / 1e9:.1f}GB limit={EGRESS_LIMIT / 1e9:.0f}GB")
    if ARMED:
        set_egress_block(over, dev)
    elif over:
        print("WOULD cut egress")
    if probe:
        nft("-c", "-f", "-", text=rules(dev)).check_returncode()
        print("nft rules ok")

    if probe or now.timestamp() - state.get("checked", 0) >= 3300:
        state["checked"] = now.timestamp()
        import oci
        vm = get_json("http://169.254.169.254/opc/v2/instance/", {"Authorization": "Bearer Oracle"})
        signer = oci.auth.signers.InstancePrincipalsSecurityTokenSigner()
        reasons = []
        try:
            free = {k: free_max(get_json(PRICE_URL.format(p))) for k, p in PARTS.items()}
            print(f"free hours: {free}")
            reasons += price_reasons(now, vm["shapeConfig"], free)
        except Exception as e:
            failed = True
            print(f"price check failed: {e!r}")
        try:
            cost = month_cost(signer, vm["tenantId"] if "tenantId" in vm else signer.tenancy_id, now)
            print(f"month cost: {cost}")
            if cost > 0:
                reasons.append(f"cost {cost}")
        except Exception as e:
            failed = True
            print(f"cost check failed: {e!r}")
        compute = oci.core.ComputeClient({"region": signer.region}, signer=signer)
        if probe:
            # A wrong etag is rejected after authorization, so nothing is stopped.
            try:
                compute.instance_action(vm["id"], "SOFTSTOP", if_match="cost-guard-probe")
                raise SystemExit("probe was accepted")
            except oci.exceptions.ServiceError as e:
                print(f"stop permission: {'ok' if e.status == 412 else 'MISSING'} ({e.status} {e.code})")
                failed |= e.status != 412
        elif add_strike(state, reasons):
            print("STOP" if ARMED else "WOULD stop", reasons)
            if ARMED:
                compute.instance_action(vm["id"], "SOFTSTOP")
                state["strikes"] = 0
        elif reasons:
            print("first strike", reasons)
    STATE.parent.mkdir(parents=True, exist_ok=True)
    STATE.write_text(json.dumps(state))
    sys.exit(failed)


if __name__ == "__main__":
    main()
