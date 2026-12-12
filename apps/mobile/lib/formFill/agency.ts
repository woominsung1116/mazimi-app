import type { ApplicationPreparation } from '../api';
import { activeMode, recordAddress } from '../applicationGuide';
import type { GuidedRow } from './fields';
import { sameFormPlan, webTarget } from './routing';

export type Section = 'method' | 'files';
// Only headings in a public benefit record. No page content or URL comes
// back to the app. The redirect to a trailing slash is used by plus.gov.kr.
export function findSection(plan: ApplicationPreparation, section: Section) {
  const url = recordAddress(plan);
  if (!url || !plan.assistance?.record || !['method', 'files'].includes(section)) return null;
  const agency = plan.assistance.record.site;
  const urls = [url];
  if (url.startsWith('https://plus.gov.kr/')) urls.push(url.replace('SrvcDtl?', 'SrvcDtl/?'));
  const selector = agency === 'youth' ? 'h3.section-tit' : agency === 'gov24' ? 'h3,h4' : 'h2,h3,h4,h5,strong,dt';
  const names =
    section === 'files'
      ? ['첨부파일', '서식/자료', '서식자료', '신청서', '신청서식', '제출서류', '구비서류']
      : ['신청방법', '신청절차', '서비스신청방법'];
  return SEARCH.replace('URLS', JSON.stringify(urls))
    .replace('SELECTOR', JSON.stringify(selector))
    .replace('LABELS', JSON.stringify(names));
}

const SEARCH =
  '(function(){' +
  "if(window!==window.top||!URLS.includes(location.href)||document.querySelector('input[type=password],input[autocomplete=one-time-code]')) return;" +
  "const el=Array.from(document.querySelectorAll(SELECTOR)).find(e=>!e.closest('nav,footer,header,[role=dialog]') && e.getClientRects().length && LABELS.includes(e.innerText.replace(/\\s+/g,'')));" +
  "if(el) el.scrollIntoView({block:'center',behavior:'instant'});" +
  "window.ReactNativeWebView.postMessage(el?'section_visible':'section_missing');})();true;";

// User-directed insertion into one focused field. The device never lets an
// agent trigger this, enumerate the inputs or receive a single input value.
// Kept separate from the future agency API that can create a draft or submit.
const destinations = new Set([
  'https://gg24.gg.go.kr/svcreqst/selectSvcReqst.do?svc_seq=850',
  'https://www.gg.go.kr/ggcare/hmpg/srap/appl/srapInfoForm.do',
  'https://youth.seoul.go.kr/cltrPass/step1.do?key=2310200023',
  'https://youth.seoul.go.kr/isltYouthSprt/step0.do?key=2308070001',
]);
const kinds = {
  name: ['신청인성명', '신청자성명', '신청인이름', '신청자이름'],
  email: ['신청인이메일', '신청자이메일', '신청인전자우편', '신청자전자우편'],
  phone: ['신청인휴대폰번호', '신청자휴대폰번호', '신청인연락처', '신청자연락처'],
  school: ['신청인학교명', '신청자학교명', '재학학교명'],
  major: ['신청인학과', '신청자학과', '재학학과'],
};
export function insertable(plan: ApplicationPreparation, url: string, row: GuidedRow) {
  if (
    !destinations.has(url) ||
    webTarget(plan)?.url !== url ||
    !plan.revision ||
    plan.policy.can_autofill !== false ||
    !['online', 'choose'].includes(activeMode(plan)) ||
    row.sensitive ||
    !row.value?.trim() ||
    !Object.prototype.hasOwnProperty.call(kinds, row.kind) ||
    row.value.length > 80 ||
    /[\u0000-\u001f\u202a-\u202e\u2066-\u2069]|[0-9]{6}\s*-?\s*[1-8][0-9]{6}/.test(row.value)
  )
    return false;
  if (row.kind === 'phone') return /^01[016789]-?\d{3,4}-?\d{4}$/.test(row.value);
  if (row.kind === 'email') return /^[\w.+-]+@[\w.-]+\.[a-z]{2,}$/i.test(row.value);
  return /^[가-힣a-zA-Z .·()-]+$/.test(row.value);
}

export function insertFocused(
  before: ApplicationPreparation,
  fresh: ApplicationPreparation,
  url: string,
  row: GuidedRow,
  confirmed: boolean,
) {
  if (
    confirmed !== true ||
    !insertable(before, url, row) ||
    !insertable(fresh, url, row) ||
    !sameFormPlan(before, fresh) ||
    before.title !== fresh.title
  )
    return null;
  const labels = kinds[row.kind as keyof typeof kinds];
  const types = row.kind === 'email' ? ['email', 'text'] : row.kind === 'phone' ? ['tel', 'text'] : ['text'];
  const literal = (value: unknown) =>
    JSON.stringify(value)
      .replace(/</g, '\\u003c')
      .replace(/\u2028/g, '\\u2028')
      .replace(/\u2029/g, '\\u2029');
  return (
    '(function(){' +
    'if(window!==window.top||location.href!==' +
    literal(url) +
    "||document.visibilityState!=='visible') return;" +
    'const el=document.activeElement;if(!(el instanceof HTMLInputElement)||!' +
    literal(types) +
    '.includes(el.type))return;' +
    "const visible=e=>e.getClientRects().length>0 && getComputedStyle(e).visibility==='visible' && getComputedStyle(e).opacity!=='0';" +
    "if(!visible(el)||el.disabled||el.readOnly||!el.form||el.form.method.toLowerCase()!=='post'||new URL(el.form.action).origin!==location.origin) return;" +
    "if(el.closest('header,footer,nav,dialog,[role=dialog],[aria-hidden=true],fieldset[disabled]')) return;" +
    "if(Array.from(document.querySelectorAll('input[type=password],input[autocomplete*=password],input[autocomplete*=one-time-code],input[autocomplete*=cc-]')).some(visible))return;" +
    "if(/(auth|pass|cert|otp|card|acct|login|identity|jumin|pay|guardian|parent|proxy|spouse)/i.test(el.id+' '+el.name+' '+el.autocomplete+' '+el.form.action))return;" +
    'if(el.labels.length!==1||!visible(el.labels[0])||!' +
    literal(labels) +
    ".includes(el.labels[0].innerText.replace(/[\\s*()]/g,'')))return;" +
    "const rect=el.getBoundingClientRect(); if(document.elementFromPoint(rect.left+rect.width/2,rect.top+rect.height/2)!==el||el.value!=='')return;" +
    'const value=' +
    literal(row.value) +
    ';if(el.maxLength>=0 && el.maxLength<value.length)return;' +
    "Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(el,value);" +
    "el.dispatchEvent(new Event('input',{bubbles:true}));})();true;"
  );
}
