import type { ApplicationPreparation } from './api';

export const channelNames = {
  visit:'방문',online:'온라인',email:'이메일',postal:'우편',phone:'전화',fax:'팩스',mobile:'기관 앱',
};
export type ChannelKey = keyof typeof channelNames;
export type GuideMode = ChannelKey | 'choose'|'automatic'|'restricted'|'referral'|'unavailable'|'redeem'|'confirm';
export const siteNames = {gov24:'정부24',youth:'온통청년',bokjiro_local:'복지로',bokjiro_national:'복지로'};
export type CatalogueRecord = {site:keyof typeof siteNames; id:string; fingerprint:string};
export interface Assistance {
  mode:GuideMode; channels:ChannelKey[]; method_hints:ChannelKey[];
  period:string|null; office:string|null; inquiry:string|null;
  instructions:string[]; record:CatalogueRecord|null;
}
const has = (obj:object,key:unknown) => typeof key === 'string' && Object.prototype.hasOwnProperty.call(obj,key);
export const guideTitle:Record<GuideMode,string> = {
  visit:'방문 전 확인',online:'온라인 접수 안내',mobile:'기관 앱에서 신청',email:'이메일 접수 준비',
  postal:'우편 접수 준비',phone:'전화 신청 준비',fax:'팩스 접수 준비',choose:'접수 방식 선택',
  automatic:'별도 신청 없이 이용',restricted:'기관에서 조건 확인',referral:'추천·기관 접수 확인',
  unavailable:'모집 일정 확인',redeem:'혜택 이용 방법',confirm:'신청 방법 확인',
};

export function activeMode(plan:ApplicationPreparation):GuideMode {
  const a=plan.assistance;
  if (!plan.policy.can_prepare) return 'unavailable';
  if (!a || plan.progress_reset || !has(guideTitle,a.mode)) return 'confirm';
  if (a.mode !== 'choose') return a.mode;
  const c=plan.selected_channel as ChannelKey;
  return has(channelNames,c) && a.channels.includes(c) ? c : 'choose';
}

// Use exclusively public plan data. No profile, local vault, typed values,
// recipient address, message sending or application state transition.
export function guideNote(plan:ApplicationPreparation) {
  const mode=activeMode(plan);
  const a=plan.assistance;
  const items=plan.tasks.filter(t=>t.kind==='document').map(t=>t.title);
  const questions:Record<GuideMode,string>={
    visit:'어디로 방문하면 되나요? 예약 여부와 신분증·서류 원본이 필요한지도 알려 주세요.',
    phone:'전화로 신청할 수 있나요? 상담 시간과 본인 확인 방법을 알려 주세요.',
    online:'현재 접수 중인 신청 페이지와 첨부파일 형식을 알려 주세요.',
    email:'접수용 이메일 주소와 제목 양식, 필요한 첨부파일을 알려 주세요.',
    fax:'접수용 팩스 번호와 수신 확인 방법을 알려 주세요.',
    postal:'받는 부서와 주소, 우편 마감 기준이 도착일인지 소인일인지 알려 주세요.',
    mobile:'신청에 사용하는 공식 앱 이름과 신청 메뉴를 알려 주세요.',
    choose:'현재 가능한 접수 방식과 방식별 마감일을 알려 주세요.',
    automatic:'별도 신청 없이 적용되는 조건과 적용 시점을 알려 주세요.',
    referral:'개인이 직접 신청할 수 있나요? 추천 기관과 내부 마감일을 알려 주세요.',
    restricted:'기관에서 확인할 조건과 절차를 알려 주세요.',
    unavailable:'다음 모집 일정과 공고를 확인할 곳을 알려 주세요.',
    redeem:'이용 대상과 인증 방법, 실제 사용처와 유효기간을 알려 주세요.',
    confirm:'개인이 신청할 수 있나요? 현재 접수 방법과 기간을 알려 주세요.',
  };
  const checklist = [plan.title,guideTitle[mode],
    a?.period && '기간 · '+a.period,mode==='visit' && a?.office && '접수처 · '+a.office,
    a?.inquiry && '문의 · '+a.inquiry,...(a?.instructions ?? []),
    ...(!['automatic','redeem','restricted','unavailable'].includes(mode) ? items.map(s=>'□ '+s) : [])
  ].filter(Boolean).join('\n');
  const message='안녕하세요. ‘'+plan.title+'’ 관련 문의드립니다. '+questions[mode];
  return {checklist,message};
}

// Explicit public detail pages only. No redirects, extra parameters, arbitrary
// paths, HTML instructions, selectors or outgoing URL supplied by a message.
export function recordAddress(plan:ApplicationPreparation): string|null {
  const r=plan.assistance?.record, d=plan.policy.notice_destination;
  if (!r || !d || !has(siteNames,r.site) || !/^[a-zA-Z0-9]{1,48}$/.test(r.id)
      || !/^[a-f0-9]{64}$/.test(r.fingerprint) || !plan.policy.can_prepare
      || plan.policy.can_autofill !== false || plan.policy.can_submit !== false
      || plan.progress_reset || d.kind !== 'information' || d.evidence !== 'link_resolver'
      || ['restricted','unavailable'].includes(activeMode(plan))) return null;
  try {
    const u=new URL(d.url);
    if(u.origin!==d.origin || u.href!==d.url || u.protocol!=='https:' || u.username || u.password || u.port || u.hash) return null;
    if(r.site==='gov24') {
      if(d.url==='https://www.gov.kr/portal/rcvfvrSvc/dtlEx/'+r.id) return d.url;
      if(u.origin!=='https://plus.gov.kr' || u.pathname!=='/portal/benefitV2/benefitTotalSrvcList/benefitSrvcDtl'
          || d.url.includes('%') || !d.url.includes('?')) return null;
      const keys=new Set<string>();
      for (const pair of d.url.slice(d.url.indexOf('?')+1).split('&')) {
        const [k,v]=pair.split('=');
        if (!k || !v || pair!==k+'='+v) return null;
        if(keys.has(k) || !(k==='svcId' && v===r.id || k==='svcSeq' && /^\d+$/.test(v) || k==='bnefType' && v==='all')) return null;
        keys.add(k);
      }
      return keys.has('svcId') ? d.url : null;
    }
    if(r.site==='youth') return d.url==='https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/'+r.id ? d.url:null;
    if(!/^WLF\d{8}$/.test(r.id)) return null;
    const expected='https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId='+r.id+
      '&wlfareInfoReldBztpCd='+(r.site==='bokjiro_local'?'02':'01');
    return d.url===expected ? d.url:null;
  } catch {return null;}
}
export function refreshedRecord(original:ApplicationPreparation,next:ApplicationPreparation) {
  const url=recordAddress(original);
  if(!url || !original.revision || original.revision!==next.revision || original.selected_channel!==next.selected_channel
    || original.assistance?.record?.fingerprint!==next.assistance?.record?.fingerprint
    || activeMode(original)!==activeMode(next) || recordAddress(next)!==url) return null;
  return url;
}

// Only short, complete requests following a list may be rebound to a pick.
export function asksToPrepare(text:string) {
  return /^(?:이거|이혜택|이것|그거)?(?:도|을|를)?(?:대신|대리)?(?:신청|접수)(?:준비)?(?:좀)?(?:해|도와)(?:줘요?|주세요)[.?!]?$/.test(text.replace(/\s/g,''));
}
