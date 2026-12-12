"""Review queue from the Rust inventory and the file-list query. Never publishes resources."""
from collections import Counter
import json
from pathlib import Path
import re
import sys

def triage(label,year):
    name=re.sub(r'\s+', '', label or '').lower()
    years=[int(y) for y in re.findall(r'(?<!\d)(20\d\d)(?!\d)',name)]
    if years and max(years)<year:
        return '이전 연도 표기'
    if re.search('안내|지침|계획|공고|리플[렛릿]|예시|예제|견본|작성법|매뉴얼|서식작성|홍보|유의사항|가이드|질의|q&a|guide|조례|규칙|법률|관련자료',name):
        return '안내·규정·예시'
    if re.search('대리|시설|기관용|동의서|위임|확약|추천서|증명서|확인서|서약|진단서|개인정보|각서|정산|신고서|계약서',name):
        return '부속·별도 대상 가능'
    if re.search('신청서|지원서|신청양식|신청서식|신청원서',name):
        return '신청서명 일치 후보'
    if re.search('양식|서식|별지',name):
        return '양식 표시'
    return '용도 확인 필요'

def action(row):
    if row['review_live']: return '검증 자원 실시간 재조회'
    if row['mode']=='unavailable': return '일정·접수 가능 여부 재확인'
    if row['restricted']: return '금융 별도 안내'
    if row['mode']=='referral': return '추천 기관과 조건 확인'
    if row['mode']=='automatic': return '이용 조건 확인'
    if row['mode']=='redeem': return '인증·이용 조건 확인'
    if row['form'] in ['web','choice']: return '공식 접수처 재조회'
    if row['mode']=='confirm': return '상세 공고 단서 검토' if row['hints'] else '접수 방법 보완'
    if row['mode']=='visit': return '방문 장소·준비물 확인'
    if row['mode']=='choose': return '사용자 접수 방식 선택'
    if row['mode']=='online': return '접수 주소 추가 검증'
    return '접수처·전달 방법 확인'

def build(rows,files,year):
    programs={r['id']:r for r in rows}
    if not rows or len(programs)!=len(rows): raise ValueError('Missing or duplicate program')
    if len({r['resource']for r in files})!=len(files) or Counter(r['id']for r in files)!=Counter({r['id']:r['candidates'] for r in rows if r['candidates']}):
        raise ValueError('Candidate lists changed. Read both snapshots again.')
    for f in files:
        f['purpose']=triage(f['label'],year)
        f['next']='자동 접근 제한 확인' if f['problem'] else '파일 원본·회차 대조' if f['has_hash'] else '공급·접근 권한 확인'
    for r in rows:
        r['next']=action(r)
    return {'count':len(rows),'mode':dict(Counter(r['mode'] for r in rows)),
            'next':dict(Counter(r['next'] for r in rows)),
            'site':dict(Counter(r['record'] or 'none' for r in rows)),
            'hints':sum(bool(r['hints']) for r in rows),
            'form':dict(Counter(r['form']for r in rows)),
            'files':dict(Counter(r['purpose']for r in files)), 'file_programs':len(set(f['id']for f in files))}

def load(path):
    with Path(path).open(encoding='utf-8') as file:
        return [json.loads(line) for line in file if line.strip()]

if __name__=='__main__':
    rows,files=map(load,sys.argv[1:3])
    print(json.dumps(build(rows,files,int(sys.argv[3])),ensure_ascii=False,indent=2))
