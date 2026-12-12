"""Daily, read-only change report. No network access or automatic approvals."""
import json
import os
import sys
import tempfile
from collections import Counter
from datetime import datetime, timezone, timedelta
from pathlib import Path
from uuid import UUID

from application_summary import triage


def snapshot(rows):
    programs, forms = {}, {}
    for row in rows:
        key = str(UUID(row['id']))
        table = forms if 'program' in row else programs
        if key in table:
            raise ValueError('duplicate record')
        table[key] = row
    if not programs or any(f['program'] not in programs for f in forms.values()):
        raise ValueError('empty or incomplete snapshot')
    return {'programs': programs, 'forms': forms}


def queue_reason(row):
    if row['status'] == 'verified' and row['expired']:
        return 'expired'
    if not row['scope']:
        return 'scope_review'
    if row['error'] or row['check'] == 'blocked':
        return 'access_review'
    if not row['hash']:
        return 'await_bytes'
    return 'review_fields' if row['status'] != 'verified' else 'monitor'


def report(old, current, now):
    events, review = [], []
    programs, forms = current['programs'], current['forms']
    if old:
        if len(programs) < len(old['programs']) * .8:
            raise ValueError('large unexpected loss, retaining baseline for review')
        for table, fields in (
            ('programs', ('notice','link','page','state','check','broken','demoted','overdue','scan','entry')),
            ('forms', ('label','hash','scope','expired','status','url_hash','check','error'))):
            before, after = old[table], current[table]
            for key in sorted(before.keys() | after.keys()):
                changes = (['added'] if key not in before else ['removed'] if key not in after
                           else [f for f in fields if before[key].get(f) != after[key].get(f)])
                if changes:
                    events.append({'type': table, 'id': key, 'fields': changes,
                                   'program': (after.get(key) or before[key]).get('program', key)})
    for key, row in forms.items():
        if triage(row['label'], now.year) == '신청서명 일치 후보':
            review.append({'resource': key, 'program': row['program'], 'reason': queue_reason(row),
                           'name': row['label'], 'host': row['host']})
    issues = [{'program': key, 'check': p['check'], 'state': p['state'], 'overdue': p['overdue'],
               'demoted': p['demoted'], 'failed_candidates': p['broken']}
              for key, p in programs.items()
              if p['check'] in ('broken','hard_fail','soft_fail','blocked') or p['demoted']
              or p['state'] != 'selected' or p['overdue'] or p['broken']]
    stats = {'at': now.isoformat(), 'baseline': not old, 'programs': len(programs), 'forms': len(forms),
             'entry_checks': Counter(p.get('scan') or 'pending_scan' for p in programs.values()),
             'review': Counter(f['reason'] for f in review), 'links_to_review': len(issues),
             'changes': len(events)}
    return {'stats': stats, 'changes': events, 'links': issues, 'forms': review}


def write(path, data):
    with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=path.parent, delete=False) as f:
        json.dump(data, f, ensure_ascii=False, separators=(',', ':'))
        f.flush()
        os.fsync(f.fileno())
    os.replace(f.name, path)


def main(folder):
    now = datetime.now(timezone(timedelta(hours=9)))
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    base = folder / 'latest.json'
    old = json.loads(base.read_text(encoding='utf-8')) if base.exists() else None
    current = snapshot(json.loads(line) for line in sys.stdin if line.strip())
    result = report(old, current, now)
    write(folder / now.strftime('changes-%Y%m%d-%H%M%S.json'), result)
    write(base, current)
    for path in sorted(folder.glob('changes-????????-??????.json'))[:-35]:
        path.unlink()
    print(json.dumps(result['stats']))


if __name__ == '__main__':
    main(Path(sys.argv[1]))
