/**
 * Protocol for an agency with a reviewed, staged application integration.
 * No default transport. A WebView message, a model or a URL is never an
 * adapter. Only the isolated test provider currently implements this.
 */
type Intake = Readonly<{ program: string; round: string; origin: string; session: string }>;
type Identity = Readonly<{ name: string; birthDate: string; phone: string }>;
const allowed = [
  'district',
  'rank',
  'residence',
  'school',
  'department',
  'semester',
  'grade',
  'exam',
  'examDate',
  'event',
  'sessionDate',
  'venue',
] as const;
type Field = (typeof allowed)[number];
type Draft = Readonly<Partial<Record<Field, string>>>;
type Review = Readonly<Intake & Draft & { version: string; expires: number }>;
type Receipt = Readonly<Intake & { version: string; attempt: string; reference: string }>;
type Stage =
  | 'ready'
  | 'identity'
  | 'waiting'
  | 'authenticated'
  | 'drafting'
  | 'review'
  | 'submitting'
  | 'unknown'
  | 'received'
  | 'cancelled'
  | 'changed';

interface Provider {
  /** Distinct from an ordinary online channel or a verified link. */
  /** Reviewed application fields, never supplied by the planner or the page. */
  readonly fields: readonly Field[];
  readonly canAutofill: true;
  readonly canSubmit: true;
  current(): Promise<Intake | null>;
  requestIdentity(identity: Identity): Promise<void>;
  authenticated(): Promise<boolean>;
  prepare(draft: Draft): Promise<void>;
  readReview(): Promise<Review>;
  /** Atomically compare version + intake and deduplicate attempts at this provider. */
  submit(expected: Review, attempt: string): Promise<void>;
  receipt(attempt: string): Promise<Receipt | null>;
}

function sameIntake(x: Intake, y: Intake | null) {
  return !!y && x.program === y.program && x.round === y.round && x.origin === y.origin && x.session === y.session;
}

const scopeKeys = ['origin', 'session', 'program', 'round'];
function exact(value: object, keys: readonly string[]) {
  return (
    Object.keys(value).length === keys.length && keys.every((k) => Object.prototype.hasOwnProperty.call(value, k))
  );
}
function short(value: unknown): value is string {
  return (
    typeof value === 'string' &&
    !!value.trim() &&
    value.length <= 180 &&
    !/[\u0000-\u001f\u202a-\u202e\u2066-\u2069]|[0-9]{6}\s*-?\s*[1-8][0-9]{6}/.test(value)
  );
}

export function webSession(provider: Provider, initial: Intake, attempt: string) {
  const origin = new URL(initial.origin);
  if (
    !exact(initial, scopeKeys) ||
    !Object.values(initial).every(short) ||
    origin.protocol !== 'https:' ||
    origin.origin !== initial.origin ||
    !/^[a-z0-9_-]{1,128}$/i.test(attempt)
  )
    throw Error('scope');
  const schema = Object.freeze([...provider.fields]);
  if (!schema.length || schema.some((k) => !allowed.includes(k)) || new Set(schema).size !== schema.length)
    throw Error('fields');
  const scope = Object.freeze({ ...initial });
  function matches(value: Review, draft: Draft) {
    return (
      exact(value, [...scopeKeys, ...schema, 'version', 'expires']) &&
      sameIntake(scope, value) &&
      short(value.version) &&
      Number.isSafeInteger(value.expires) &&
      value.expires > Date.now() &&
      schema.every((k) => value[k] === draft[k] && short(draft[k]))
    );
  }
  let stage: Stage = 'ready';
  let review: Review | null = null;
  function requireStep(expected: Stage) {
    if (stage !== expected) throw Error('step');
  }
  async function check(expected: Stage) {
    const current = await provider.current();
    requireStep(expected);
    if (
      provider.canAutofill !== true ||
      provider.canSubmit !== true ||
      provider.fields.length !== schema.length ||
      schema.some((k, i) => provider.fields[i] !== k) ||
      !sameIntake(scope, current)
    ) {
      stage = 'changed';
      throw Error('scope');
    }
  }
  async function receipt() {
    requireStep('unknown');
    await check('unknown');
    const r = await provider.receipt(attempt);
    requireStep('unknown');
    if (
      !r ||
      !review ||
      !exact(r, [...scopeKeys, 'version', 'attempt', 'reference']) ||
      !sameIntake(scope, r) ||
      r.version !== review.version ||
      r.attempt !== attempt ||
      !short(r.reference)
    )
      return null;
    await check('unknown');
    stage = 'received';
    review = null;
    return Object.freeze({ ...r });
  }
  return {
    stage: (): Stage => stage,
    // Only after the separate, explicit identity request action. Do not
    // persist the fields or accept the user's verification code/password.
    async requestIdentity(identity: Identity, confirmed: boolean) {
      requireStep('ready');
      if (confirmed !== true) return;
      stage = 'identity';
      try {
        await check('identity');
        await provider.requestIdentity({
          name: identity.name,
          birthDate: identity.birthDate,
          phone: identity.phone,
        });
        requireStep('identity');
        stage = 'waiting';
      } catch (e) {
        stage = 'cancelled';
        throw e;
      }
    },
    async resume() {
      requireStep('waiting');
      if (!(await provider.authenticated())) return false;
      await check('waiting');
      stage = 'authenticated';
      return true;
    },
    async draft(fields: Draft) {
      requireStep('authenticated');
      stage = 'drafting';
      try {
        const input = Object.freeze({ ...fields });
        if (!exact(input, schema) || schema.some((k) => !short(input[k])) || !(await provider.authenticated()))
          throw Error('fields');
        await check('drafting');
        await provider.prepare(input);
        const snapshot = Object.freeze({ ...(await provider.readReview()) });
        await check('drafting');
        if (!matches(snapshot, input)) throw Error('review');
        review = snapshot;
        stage = 'review';
        return snapshot;
      } catch (e) {
        stage = 'changed';
        throw e;
      }
    },
    cancel() {
      if (stage === 'submitting' || stage === 'received' || stage === 'unknown') return;
      stage = 'cancelled';
      review = null;
    },
    // The exact object displayed by the device, not text supplied by the planner.
    async confirm(displayed: Review, confirmed: boolean) {
      requireStep('review');
      if (!review || displayed !== review || confirmed !== true) throw Error('approval');
      stage = 'submitting';
      try {
        await check('submitting');
        if (!(await provider.authenticated())) throw Error('identity');
        const fresh = Object.freeze({ ...(await provider.readReview()) });
        await check('submitting');
        if (!matches(fresh, review) || fresh.version !== review.version || fresh.expires !== review.expires)
          throw Error('changed');
      } catch (e) {
        stage = 'changed';
        review = null;
        throw e;
      }
      try {
        await provider.submit(review, attempt);
      } catch {
        stage = 'unknown';
        return null;
      }
      stage = 'unknown';
      return receipt();
    },
    // A lost response may mean the agency already accepted the form.
    // Only read back the receipt. Never repeat a submission.
    receipt,
  };
}
