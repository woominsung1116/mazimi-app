import unittest
from datetime import datetime
from application_watch import snapshot, report, queue_reason


class Watch(unittest.TestCase):
    def test_delta(self):
        p = dict(id='00000000-0000-0000-0000-000000000001', notice='v1', check='ok',
                 state='selected', overdue=False, demoted=False, broken=0)
        f = dict(id='00000000-0000-0000-0000-000000000002', program=p['id'], host='example.org',
                 status='candidate', scope=False, hash=None, label='신청서.pdf', check=None, error=None)
        old = snapshot([p,f])
        now = datetime(2026,12,13)
        self.assertEqual(report(old,old,now)['changes'], [])
        changed = snapshot([dict(p, notice='v2',check='broken'),dict(f,hash='new')])
        delta = report(old,changed,now)
        self.assertEqual([e['fields'] for e in delta['changes']], [['notice','check'],['hash']])
        self.assertEqual(len(delta['links']), 1)
        self.assertEqual(delta['forms'][0]['reason'],'scope_review')
        self.assertEqual(queue_reason(dict(f, scope=True, error='robots')),'access_review')
        self.assertEqual(queue_reason(dict(f, scope=True)),'await_bytes')
        self.assertEqual(queue_reason(dict(f, status='verified', expired=True)),'expired')
        for rows in ([],[f],[p,p],[p,f,f]):
            with self.assertRaises(ValueError):
                snapshot(rows)


if __name__ == '__main__':
    unittest.main()
