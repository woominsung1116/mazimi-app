#!/bin/bash
# Sets the 2026-12-09 privacy policy's dates from the deploy date, before the
# build that ships it (docs/oracle-runbook.md §3, 최초 배포):
#   scripts/set-policy-dates.sh DEPLOY_DATE        DEPLOY_DATE as YYYY-MM-DD (KST)
#
# Owner decision 2026-12-09:
# - announced (공고일) = the deploy date;
# - the policy's 시행일, the start of behaviour event collection and of AI 비서
#   대화 학습 = deploy + 7 (a normal change, noticed 7 days ahead);
# - the start of the 12-month AI 비서 conversation period = deploy + 30 (an
#   important change, noticed 30 days ahead).
# Each date is 00:00 KST; the migration and the read-only check hold the
# UTC instant (the day before, 15:00).
#
# Every copy is rewritten together, or none is:
#   crates/core/src/privacy_policy.rs      EFFECTIVE_DATE, BEHAVIOR_EVENTS_FROM,
#                                          ASSISTANT_TRAINING_FROM,
#                                          ASSISTANT_12_MONTH_RETENTION_FROM
#   apps/mobile/constants/legal.ts         the same three, and announced
#   infra/migrations/20261209950001_*.sql  the triggers' start instant
#   scripts/sql/check-behavior-events-before-policy.sql
#   apps/mobile/scripts/check-event-queue.cjs   the "never moves" values
# Each file is replaced whole (mv), and only after every file's rewrite
# succeeded; should a replace still fail midway, restore all five with
# git checkout -- <the five files>. Then the existing checks confirm they
# agree: cargo test -p mazimi-core privacy_policy (no database), the API's
# events_wait_for_the_start, and apps/mobile: node --test
# scripts/check-event-queue.cjs.
#
# GUARD: run this only before migration 20261209950001 lands on main, and so
# before any database applies it. Once a database records its checksum
# (_sqlx_migrations) the file must never change again, and the dates are
# fixed for good (they never move with a later policy version). The script
# refuses when origin/main already holds the migration (git fetch first).
# Also check, in the Supabase SQL editor:
#   SELECT count(*) FROM _sqlx_migrations WHERE version = 20261209950001;
# It must be 0. The script cannot reach the database and does not try.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

[[ $# -eq 1 && "$1" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || {
    echo "usage: $0 DEPLOY_DATE (YYYY-MM-DD, KST)" >&2
    exit 2
}

# Dates and instants, computed in UTC arithmetic on calendar days.
read -r ANNOUNCED EFFECTIVE EFFECTIVE_UTC CUTOVER < <(perl -MTime::Local=timegm -e '
    my ($y, $m, $d) = split /-/, $ARGV[0];
    my $t = eval { timegm(0, 0, 0, $d, $m - 1, $y) };
    my @c = defined $t ? gmtime($t) : ();
    exit 3 unless @c && $c[5] + 1900 == $y && $c[4] + 1 == $m && $c[3] == $d;
    my $today = do { my @k = gmtime(time + 9 * 3600); timegm(0, 0, 0, $k[3], $k[4], $k[5]) };
    exit 4 if $t < $today;
    my $day = sub { my @g = gmtime($t + $_[0] * 86400); sprintf "%04d-%02d-%02d", $g[5] + 1900, $g[4] + 1, $g[3] };
    my @u = gmtime($t + 7 * 86400 - 9 * 3600);
    printf "%s %s %04d-%02d-%02dT%02d:00:00 %s\n", $day->(0), $day->(7),
        $u[5] + 1900, $u[4] + 1, $u[3], $u[2], $day->(30);
' "$1") || {
    echo "set-policy-dates: $1 is not a calendar date from today (KST) on" >&2
    exit 2
}
EFFECTIVE_INSTANT="${EFFECTIVE_UTC/T/ }+00"

MIGRATION=infra/migrations/20261209950001_behavior_events_from_policy_date.sql
if git -C "$ROOT" rev-parse -q --verify refs/remotes/origin/main >/dev/null 2>&1 &&
    git -C "$ROOT" cat-file -e "origin/main:$MIGRATION" 2>/dev/null; then
    echo "set-policy-dates: origin/main already holds $MIGRATION; its dates are fixed" >&2
    exit 1
fi

# One perl pass per file: each pattern must match exactly as often as listed,
# else nothing is written.
rewrite() {
    local file="$ROOT/$1"
    shift
    perl -e '
        my ($file, @subs) = @ARGV;
        local $/; open my $in, "<", $file or die "$file: $!\n"; my $text = <$in>; close $in;
        while (my ($pattern, $value, $count) = splice @subs, 0, 3) {
            my $n = 0;
            $n++ while $text =~ /$pattern/g;
            die "$file: expected $count of /$pattern/, found $n\n" unless $n == $count;
            $text =~ s/$pattern/$1$value$2/g;
        }
        print $text;
    ' "$file" "$@" > "$file.dates.tmp"
}

DAY='[0-9]{4}-[0-9]{2}-[0-9]{2}'
INSTANT="$DAY [0-9]{2}:[0-9]{2}:[0-9]{2}\\+00"
FILES=(
    crates/core/src/privacy_policy.rs
    apps/mobile/constants/legal.ts
    infra/migrations/20261209950001_behavior_events_from_policy_date.sql
    scripts/sql/check-behavior-events-before-policy.sql
    apps/mobile/scripts/check-event-queue.cjs
)
trap 'for f in "${FILES[@]}"; do rm -f -- "$ROOT/$f.dates.tmp"; done' EXIT

rewrite crates/core/src/privacy_policy.rs \
    "(pub const EFFECTIVE_DATE: &str = \")$DAY(\";)" "$EFFECTIVE" 1 \
    "(pub const BEHAVIOR_EVENTS_FROM: &str = \")$DAY(\";)" "$EFFECTIVE" 1 \
    "(pub const ASSISTANT_TRAINING_FROM: &str = \")$DAY(\";)" "$EFFECTIVE" 1 \
    "(pub const ASSISTANT_12_MONTH_RETENTION_FROM: &str = \")$DAY(\";)" "$CUTOVER" 1
rewrite apps/mobile/constants/legal.ts \
    "(announced: \")$DAY(\")" "$ANNOUNCED" 1 \
    "(effective: \")$DAY(\")" "$EFFECTIVE" 1 \
    "(export const BEHAVIOR_EVENTS_FROM = \")$DAY(\";)" "$EFFECTIVE" 1 \
    "(export const ASSISTANT_12_MONTH_RETENTION_FROM = \")$DAY(\";)" "$CUTOVER" 1
rewrite "$MIGRATION" \
    "(')$INSTANT('::timestamptz)" "$EFFECTIVE_INSTANT" 1
rewrite scripts/sql/check-behavior-events-before-policy.sql \
    "(_at < ')$INSTANT(')" "$EFFECTIVE_INSTANT" 4 \
    "(day < DATE ')$DAY(')" "$EFFECTIVE" 1
rewrite apps/mobile/scripts/check-event-queue.cjs \
    "(assert\\.equal\\(cutover, \")$DAY(\", \"the cutover never moves\"\\);)" "$CUTOVER" 1 \
    "(assert\\.equal\\(constant\\(\"BEHAVIOR_EVENTS_FROM\"\\), \")$DAY(\", \"the events start never moves\"\\);)" "$EFFECTIVE" 1

for f in "${FILES[@]}"; do
    mv -f -- "$ROOT/$f.dates.tmp" "$ROOT/$f"
done
echo "announced $ANNOUNCED, 시행일, events and training $EFFECTIVE (from $EFFECTIVE_INSTANT), 12 months from $CUTOVER"
