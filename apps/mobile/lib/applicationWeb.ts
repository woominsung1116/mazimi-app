import type { ApplicationPreparation } from './api';

export interface BrowserStep {
  site: keyof typeof sites;
  origin: string;
  fingerprint: string;
  can_submit: false;
}

// Public GET destinations only. Never use login or return URLs from a model,
// window message, webpage or conversation history.
const sites = {
  gg24: {
    application: 'https://gg24.gg.go.kr/svcreqst/selectSvcReqst.do?svc_seq=850',
    login: 'https://gg24.gg.go.kr/login/login.do',
  },
  naju_suit: {
    application:'https://www.naju.go.kr/najuyouth/policy/index?mode=apply&idx=3',
    login:'https://www.naju.go.kr/www/support/member_login?return_url=/',
  },
  naju_photo: {
    application:'https://www.naju.go.kr/najuyouth/policy/index?mode=apply&idx=4',
    login:'https://www.naju.go.kr/www/support/member_login?return_url=/',
  },
  ggcare: {
    application: 'https://www.gg.go.kr/ggcare/hmpg/srap/appl/srapInfoForm.do',
    login: 'https://www.gg.go.kr/ggcare/hmpg/user/logi/login.do',
  },
};

export function browserStep(value: unknown): BrowserStep | null {
  const s = value as Partial<BrowserStep> | null;
  if (!s || typeof s.site!=='string' || !Object.prototype.hasOwnProperty.call(sites,s.site) || s.can_submit !== false
      || typeof s.fingerprint !== 'string' || !/^[a-f0-9]{64}$/.test(s.fingerprint)
      || s.origin !== new URL(sites[s.site].login).origin) return null;
  return {site:s.site, origin:s.origin, fingerprint:s.fingerprint, can_submit:false};
}

// Tapping the online button selects this channel for navigation only. Don't
// override a saved offline choice, start a journey or mark an application.
export function loginAfterRefresh(step: BrowserStep, plan: ApplicationPreparation) {
  const fresh = browserStep(plan.browser_step);
  if (!fresh || fresh.fingerprint !== step.fingerprint || fresh.site !== step.site
      || fresh.origin !== step.origin || plan.policy.can_submit !== false
      || plan.progress_reset || !plan.policy.workflow.channels.some(c => c.id === 'online')
      || (plan.selected_channel != null && plan.selected_channel !== 'online')) return null;
  const url = guidedApplication({...plan, selected_channel:'online'});
  const target = sites[fresh.site];
  return url === target.application && pageOrigin(url) === pageOrigin(target.login)
    ? {url, login:target.login} : null;
}

/** The user chose the online channel. Never accept a model URL or a notice. */
export function guidedApplication(plan?: ApplicationPreparation): string | null {
  if (!plan?.page_guidance || !plan.policy.can_prepare || plan.policy.workflow.no_application_required
      || plan.selected_channel !== 'online') return null;
  const d = plan.policy.destination;
  if (!d || (d.kind !== 'login_required' && d.kind !== 'application')
      || (d.evidence !== 'link_resolver' && d.evidence !== 'reviewed_application')
      || !d.origin || pageOrigin(d.url) !== d.origin) return null;
  const host = new URL(d.url).hostname;
  return host === 'gov.kr' || host.endsWith('.go.kr') || host.endsWith('.gov.kr') ||
    (d.evidence === 'reviewed_application' && (host.endsWith('.ac.kr') || host.endsWith('.or.kr'))) ? d.url : null;
}

/** The page may signal a stage, never a URL, a value, a tool or completion. */
export const stages = {
  looking: '신청서 위치를 확인하고 있어요.',
  form: '신청서 입력란을 찾았어요. 내용을 확인하고 직접 입력해 주세요.',
  identity: '본인 인증이 필요해요. 기관 화면에서 직접 인증해 주세요.',
  payment: '결제 단계예요. 금액과 수취처를 확인하고 직접 승인해 주세요.',
  submit: '제출 전 내용을 검토하고 기관 화면에서 직접 제출해 주세요.',
  manual: '기관 화면에서 이어서 진행해 주세요.',
  outside: '다른 사이트나 새 창으로 이동해야 해요. 기본 브라우저에서 처음부터 진행할 수 있어요.',
} as const;
export type WebStage = keyof typeof stages;

export function readStage(data: string): WebStage | null {
  switch (data) {
    case 'form': case 'identity': case 'payment': case 'submit': case 'manual': return data;
    default: return null;
  }
}

export function pageOrigin(url: string): string | null {
  try {
    const u = new URL(url);
    if (u.protocol !== 'https:' || u.username || u.password || u.port || !u.hostname) return null;
    return u.origin;
  } catch { return null; }
}

/**
 * One inspection of an already approved, on-screen page. Only structural
 * markers and public action labels are consulted, never field contents.
 * The page cannot supply instructions. No clicks, DOM writes or requests.
 */
export function locateApplication(origin: string): string {
  return `(function(){
    if (window.top !== window || location.origin !== ${JSON.stringify(origin)}) return;
    const root = document.querySelector('main,[role=main]') || document.body;
    if (!root) return;
    const visible = el => el.getClientRects().length && getComputedStyle(el).visibility !== 'hidden';
    const find = sel => Array.from(root.querySelectorAll(sel)).find(visible);
    const action = re => Array.from(root.querySelectorAll('button,a,[role=button],h1,h2,legend'))
      .find(el => visible(el) && !el.isContentEditable && !el.closest('header,nav,footer')
        && re.test((el.getAttribute('aria-label') || el.innerText || '').slice(0,64).replace(/\\s/g,'')));
    const report = (stage,el) => {
      if (el) el.scrollIntoView({block:'center',behavior:'instant'});
      window.ReactNativeWebView.postMessage(stage);
    };
    const auth = find('input[type=password],input[autocomplete=one-time-code],input[autocomplete=current-password]')
      || action(/본인인증|인증번호|인증하기|본인확인|간편인증|로그인|전자서명|인증서선택|공동인증|휴대폰인증|패스키/);
    if (auth) return report('identity',auth);
    const payment = find('input[autocomplete^="cc-"]') || action(/결제|납부하기|카드승인|이체승인|송금하기/);
    if (payment) return report('payment',payment);
    const field = find('input:not([type=hidden]):not([type=submit]):not([type=button]):not([disabled]),textarea,select');
    if (field) return report('form',field);
    const final = action(/최종제출|제출하기|접수완료|신청완료|동의하고신청|신청서제출|신청확정/);
    if (final) return report('submit',final);
    const entry = action(/신청서작성|온라인신청|신청하기|접수하기/);
    return report('manual',entry);
  })();true;`;
}
