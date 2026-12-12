import type { ApplicationPreparation, ApplicationResource } from '../api';
import { browserStep, guidedApplication, loginAfterRefresh } from '../applicationWeb';

export type FormIntent = 'auto' | 'file' | 'web';
export type FormRoute = 'file' | 'web' | 'choice' | 'guided' | 'review' | 'unavailable';

export function formIntent(text: string): FormIntent | null {
  const request = text.replace(/\s/g, '').replace(/^(?:이혜택|이거|여기)의?/, '');
  const form = /^(?:신청서류|서류|서식|신청서|지원서|양식)[을를]?/;
  const first = form.test(request);
  const body = request.replace(form, '');
  const via = /^(?:(온라인|웹|홈페이지|사이트)(?:에서|으로)?|(파일|한글|pdf)(?:로된|로)?)/i.exec(body);
  const after = body.slice(via?.[0].length ?? 0);
  if (!first && !form.test(after)) return null;
  const verb = first ? after : after.replace(form, '');
  if (!/^(?:좀)?(?:작성도우미(?:열어|켜)|도우미(?:열어|켜)|작성(?:좀)?(?:해|도와)|쓰는거도와|써|채워)(?:줘요?|주세요)[.!?]?$/.test(verb)) return null;
  return via ? via[1] ? 'web' : 'file' : 'auto';
}

export function webTarget(plan: ApplicationPreparation) {
  if (!['web','choice'].includes(plan.form_route ?? '') || plan.policy.can_submit !== false
      || plan.progress_reset || (plan.selected_channel != null && plan.selected_channel !== 'online')
      || !plan.policy.workflow.channels.some(c => c.id === 'online')) return null;
  const url = guidedApplication({...plan, selected_channel:'online'});
  if (!url) return null;
  const step = browserStep(plan.browser_step);
  if (step) return loginAfterRefresh(step, plan);
  return {url, login:undefined};
}

export function verifiedFile(resource: ApplicationResource, now = Date.now()) {
  if (resource.kind !== 'template' || resource.access !== 'direct' || !(Date.parse(resource.valid_until) > now)
      || !/^[a-f0-9]{64}$/i.test(resource.content_hash ?? '')) return false;
  try {
    const url = new URL(resource.url);
    return url.protocol === 'https:' && !url.username && !url.password && !url.port;
  } catch { return false; }
}

// A requested channel may narrow, never widen, the choices the server returned.
// A resolver URL can change without a checklist revision, so bind both.
export function selectFormTool(plan: ApplicationPreparation, intent: FormIntent, now = Date.now()): FormRoute {
  if (!plan.policy.can_prepare || plan.policy.workflow.no_application_required || plan.form_route === 'unavailable') return 'unavailable';
  if (plan.progress_reset || !plan.form_route || plan.form_route === 'review'
      || ['restricted','referral','automatic','unavailable'].includes(plan.assistance?.mode ?? '')
      || (plan.assistance?.mode === 'redeem' && plan.form_route === 'guided')) return 'review';
  const file = (plan.form_route === 'file' || plan.form_route === 'choice')
    && plan.policy.resources?.templates.some(t => verifiedFile(t, now));
  const web = !!webTarget(plan);
  if (intent === 'web') return web ? 'web' : 'review';
  if (intent === 'file') return file ? 'file' : 'review';
  if (plan.form_route === 'choice' && (!web || !file)) return 'review';
  if (file && web) return 'choice';
  if (file) return 'file';
  if (web) return 'web';
  return plan.form_route === 'guided' ? 'guided' : 'review';
}

export function sameFormPlan(a: ApplicationPreparation, b: ApplicationPreparation) {
  const x = webTarget(a), y = webTarget(b);
  return !!a.revision && a.revision === b.revision && a.form_route === b.form_route &&
    a.selected_channel === b.selected_channel && x?.url === y?.url && x?.login === y?.login &&
    a.browser_step?.fingerprint === b.browser_step?.fingerprint;
}
