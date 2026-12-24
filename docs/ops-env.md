# Operator environment variables

The repository names no production host, account or key. Scripts and runbooks
that reach production read these variables from the operator's shell. Keep the
values in a private place (a password manager or an untracked `~/.mazimi-ops.env`),
never in this repository.

| Variable | Meaning | Read by |
|---|---|---|
| `MAZIMI_HOST` | Production server address (IP or DNS name) | `scripts/forms/auto/run.sh`; DNS and console runbooks (`docs/mazimi-gabia-domain-setup.md`, `docs/mazimi-temporary-domain-console-setup.md`) |
| `MAZIMI_SSH_USER` | SSH login on that server | `scripts/forms/auto/run.sh` |
| `MAZIMI_SSH_KEY` | Path to the SSH private key for that login | `scripts/forms/auto/run.sh` |
| `MAZIMI_SQL_RO` | Server-side command that runs SQL from stdin with a read-only database role | `scripts/forms/auto/run.sh`, `scripts/forms/auto/*.sql` |
| `MAZIMI_DEPLOY_DIR` | Checkout directory on the server, default `/opt/mazimi` | `scripts/oracle-bootstrap.sh`; `scripts/deploy.sh` rewrites the systemd units to the checkout it runs from |
| `MAZIMI_API_URL` | Public API origin, e.g. `https://api.example.org` | `scripts/forms/auto/verify-prod.sh`, `scripts/forms/import-templates.mjs`, mobile builds (`EXPO_PUBLIC_API_URL`), runbooks |
| `MAZIMI_APP_URL` | Public web app origin | README, team and store guides |

Scripts that need a variable stop with `set MAZIMI_…` when it is missing; none
falls back to a built-in host.

Server-side settings (database, OAuth, crawler identity such as
`CORPORATE_BOT_CONTACT_URL`) live in `.env.production` on the server; see
`.env.production.example`.

### Sign in with Apple

| Variable | Meaning | Default |
|---|---|---|
| `APPLE_TEAM_ID` | Apple Developer Team ID (Membership details) | none |
| `APPLE_KEY_ID` | Key ID of a key with "Sign in with Apple" enabled (Certificates, Identifiers & Profiles → Keys) | none |
| `APPLE_PRIVATE_KEY` | That key's `.p8` PEM; on one line, line breaks as `\n` | none |
| `APPLE_BUNDLE_ID` | Audience Apple identity tokens must carry (the iOS bundle ID) | `kr.mazimi.app` |
| `APPLE_SIGNIN_ENABLED` | `false` (or `0`) is a kill switch for new Apple sign-ins | on |

Apple requires apps to revoke a user's Apple grant when the account is
deleted, and revocation needs the key. So Apple sign-in is offered only when
all three key variables are set and the PEM parses as an ES256 key (checked
once at API startup; an unparsable key logs a warning). Otherwise
`/auth/providers` reports `apple: false` and `POST /api/v1/auth/apple/native`
answers 503.

`APPLE_SIGNIN_ENABLED=false` stops new Apple sign-ins only. Deleting an
existing Apple account still revokes its grant whenever the key is set.
Revocation is best-effort: if Apple's endpoints fail or the app sends no
code, the account is deleted anyway and the API logs
`Apple token revocation skipped` with the reason. The App ID needs the
"Sign in with Apple" capability.

### Kakao unlink on account deletion

| Variable | Meaning | Read by |
|---|---|---|
| `KAKAO_ADMIN_KEY` | Admin key of the Kakao app that `KAKAO_CLIENT_ID` belongs to ([앱] > [어드민 키] at developers.kakao.com; only the app owner sees it) | worker (`crates/worker/src/kakao_unlink.rs`), not the API |
| `WITHDRAWAL_NUMBERS_ENABLED` | Whether a deletion keeps two numbers for some days: the Kakao member number (7 days at most, for the unlink) and the random account number (10 days, so a restore deletes the account again). Default off; only `true`/`1`/`yes`/`on` turns it on | api and worker (`crates/core/src/accounts.rs`): set the same value for both |

The switch comes last, in this order:

1. Publish the privacy policy that names both numbers and their periods, on
   the web and in the app, and wait for its effective date.
2. Set `KAKAO_ADMIN_KEY`.
3. Set `WITHDRAWAL_NUMBERS_ENABLED=true` and recreate the api and the worker.

While it is off, a deletion leaves nothing behind: nobody is unlinked at
Kakao, no event opens, and a restore can bring back members who withdrew after
the backup. The worker says so once at start. Turned off later, the numbers
already kept are still used and still leave after their period.

Kakao requires a service to unlink a member who withdraws. With the switch on,
deleting the account writes the Kakao member number to `kakao_unlink_jobs`; the worker asks
Kakao every ten minutes and deletes the row once Kakao has unlinked, or after
7 days. Where the key limits its APIs or IP addresses ([사용 가능 API],
[호출 허용 IP 주소]), allow 연결 해제 and the server's outgoing address. Without
the key the worker warns once at start, deletions work as before, and nobody
is unlinked. The operational event `job:kakao_unlink` opens when Kakao refuses
the key, when a number was dropped without an unlink, and, without a key, while
a deleted account waits. It closes by itself on the first pass without a
problem.

### General financial products (금융 콘텐츠 운영 E안)

| Variable | Meaning | Read by |
|---|---|---|
| `FSS_FINANCIAL_COLLECTION_ENABLED` | Collect general bank deposit, savings and loan products from the 금융감독원 비교공시 API. Default `false` (compose passes `false` when unset); only `true`/`1`/`yes`/`on` turns it on. Needs `FSS_API_KEY` as well. | worker `daily:financial` (`crates/worker/src/sources/financial.rs`) |

Turning collection back on does not show the products: every row of the
`fss_financial` source stays out of the public catalogue while
`withheld_program_sources` lists that source
(`infra/migrations/20261209800001_withheld_program_sources.sql`). Showing them
again is deleting that row, a separate decision. Admin routes see the rows
either way.

## Mobile builds

`apps/mobile/eas.json` carries no API origin. Each build profile names its EAS
environment (`development`, `preview`, `production`); set
`EXPO_PUBLIC_API_URL` to `MAZIMI_API_URL` in each of them once:

```bash
cd apps/mobile
npx eas-cli env:create --environment production --name EXPO_PUBLIC_API_URL \
  --value "$MAZIMI_API_URL" --visibility plaintext
# repeat for --environment preview and --environment development
```

A release build without it stops at start (`lib/apiBaseUrl.ts`) rather than
calling a wrong host.
