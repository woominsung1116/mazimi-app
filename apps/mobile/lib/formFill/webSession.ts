/**
 * Protocol for an agency with a reviewed, staged application integration.
 * No default transport. A WebView message, a model or a URL is never an
 * adapter. Only the isolated test provider currently implements this.
 */
type Intake = Readonly<{program:string; round:string; origin:string; session:string}>;
type Identity = Readonly<{name:string; birthDate:string; phone:string}>;
type Draft = Readonly<{district:string; rank:string; residence:string}>;
type Review = Readonly<Intake & Draft & {version:string; expires:number}>;
type Receipt = Readonly<Intake & {version:string; reference:string}>;
type Stage = 'ready'|'identity'|'waiting'|'authenticated'|'drafting'|'review'|'submitting'|'unknown'|'received'|'cancelled'|'changed';

interface Provider {
  /** Distinct from an ordinary online channel or a verified link. */
  readonly canAutofill: true;
  readonly canSubmit: true;
  current(): Promise<Intake | null>;
  requestIdentity(identity:Identity): Promise<void>;
  authenticated(): Promise<boolean>;
  prepare(draft:Draft): Promise<void>;
  readReview(): Promise<Review>;
  /** Atomically compare version + intake and deduplicate attempts at this provider. */
  submit(expected:Review, attempt:string): Promise<void>;
  receipt(attempt:string): Promise<Receipt | null>;
}

function sameIntake(x:Intake, y:Intake | null) {
  return !!y && x.program === y.program && x.round === y.round && x.origin === y.origin && x.session === y.session;
}

function unchanged(x:Review, y:Review) {
  return sameIntake(x,y) && x.version === y.version && x.expires === y.expires &&
    x.district === y.district && x.rank === y.rank && x.residence === y.residence;
}

export function webSession(provider:Provider, initial:Intake, attempt:string) {
  if (!attempt || !initial.session || !initial.round || !initial.program || !initial.origin.startsWith('https://')) throw Error('scope');
  const scope = Object.freeze({...initial});
  let stage:Stage = 'ready';
  let review:Review | null = null;
  function requireStep(expected:Stage) { if (stage !== expected) throw Error('step'); }
  async function check(expected:Stage) {
    const current = await provider.current();
    requireStep(expected);
    if (provider.canAutofill !== true || provider.canSubmit !== true || !sameIntake(scope,current)) {
      stage = 'changed'; throw Error('scope');
    }
  }
  async function receipt() {
    requireStep('unknown');
    const r = await provider.receipt(attempt);
    requireStep('unknown');
    if (!r || !review || !sameIntake(scope,r) || r.version !== review.version || !r.reference.trim()) return null;
    stage = 'received';
    review = null;
    return Object.freeze({...r});
  }
  return {
    stage: ():Stage => stage,
    // Only after the separate, explicit identity request action. Do not
    // persist the fields or accept the user's verification code/password.
    async requestIdentity(identity:Identity, confirmed:boolean) {
      requireStep('ready');
      if (confirmed !== true) return;
      stage = 'identity';
      try {
        await check('identity');
        await provider.requestIdentity({name:identity.name,birthDate:identity.birthDate,phone:identity.phone});
        requireStep('identity'); stage = 'waiting';
      } catch (e) { stage = 'cancelled'; throw e; }
    },
    async resume() {
      requireStep('waiting');
      if (!await provider.authenticated()) return false;
      await check('waiting'); stage = 'authenticated'; return true;
    },
    async draft(fields:Draft) {
      requireStep('authenticated'); stage = 'drafting';
      try {
        await check('drafting');
        const input = {district:fields.district, rank:fields.rank, residence:fields.residence};
        await provider.prepare(input);
        const snapshot = Object.freeze({...await provider.readReview()});
        await check('drafting');
        if (!sameIntake(scope,snapshot) || !snapshot.version || !(snapshot.expires > Date.now())
            || !unchanged(snapshot,{...snapshot,...input})) throw Error('review');
        review = snapshot;
        stage = 'review';
        return snapshot;
      } catch (e) { stage = 'changed'; throw e; }
    },
    cancel() {
      if (stage === 'submitting' || stage === 'received' || stage === 'unknown') return;
      stage = 'cancelled'; review = null;
    },
    // The exact object displayed by the device, not text supplied by the planner.
    async confirm(displayed:Review, confirmed:boolean) {
      requireStep('review');
      if (!review || displayed !== review || confirmed !== true) throw Error('approval');
      stage = 'submitting';
      try {
        await check('submitting');
        const fresh = await provider.readReview();
        if (!unchanged(review,fresh) || !(fresh.expires > Date.now()) || !await provider.authenticated()) throw Error('changed');
      } catch (e) { stage = 'changed'; review = null; throw e; }
      try { await provider.submit(review,attempt); }
      catch { stage = 'unknown'; return null; }
      stage = 'unknown';
      return receipt();
    },
    // A lost response may mean the agency already accepted the form.
    // Only read back the receipt. Never repeat a submission.
    receipt,
  };
}
