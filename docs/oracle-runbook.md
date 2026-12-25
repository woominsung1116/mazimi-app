# Mazimi Oracle Cloud 운영 런북

이 문서는 Oracle Cloud VM으로 API·웹·worker를 옮길 때의 실행 순서와
롤백 기준을 고정한다. 현재 권장 1단계는 **컴퓨팅만 Oracle로 옮기고
PostgreSQL은 Supabase에 유지**하는 것이다. DB까지 VM으로 옮기는 작업은
별도 컷오버로 하고, 그때 새 VM의 DB에 백업을 복원해 내용을 확인한 뒤 전환한다.

## 1. 목표 구성

```text
Internet → OCI NSG (22/80/443만) → Caddy → Web / API
                                      └── Worker (외부 포트 없음)
API / Worker ── TLS ── Supabase PostgreSQL
백업 ──────────────── OCI Object Storage 또는 별도 S3 저장소
```

2026-12-08에 확인한 운영 구성은 VM이 `ap-osaka-1`(일본), Supabase DB가 `ap-northeast-2`(서울)이고, DB 백업은 VM의 `/opt/mazimi/backups`에 매일 만들어 7일이 지나면 지운다(`mazimi-backup.timer`). 개인정보처리방침 제6조의 국외 이전 항목이 이 구성을 기준으로 하므로, 리전이나 백업 위치를 바꾸면 방침도 함께 고친다.

OCI는 서브넷 전체보다 VNIC 단위로 적용하기 쉬운 Network Security Group을
권장한다. VM에는 22번을 관리자 IP에만, 80/443만 전체에 공개한다. 5432는
Compose에서 호스트 포트로 게시하지 않으며 NSG에도 열지 않는다.
[OCI 네트워크 보안 공식 문서](https://docs.oracle.com/en-us/iaas/Content/Network/Concepts/securitylists.htm)

## 2. VM 준비

1. 현재 운영 서버는 Oracle Linux 9.7(aarch64)이다. 새 VM은 Ubuntu 24.04 LTS
   플랫폼 이미지로 만든다. 4번의 부트스트랩 스크립트는 Ubuntu에서만 실행된다.
   Ubuntu 이미지의 기본 SSH 사용자는 `ubuntu`다.
   [OCI 플랫폼 이미지 공식 문서](https://docs.oracle.com/en-us/iaas/Content/Compute/References/images.htm)
2. 운영용 SSH 키만 등록하고 비밀번호 로그인을 사용하지 않는다.
3. 저장공간은 Docker 이미지, 로그, 백업 증가분을 포함해 잡는다. DB를 VM에
   둘 경우 별도 Block Volume과 OCI 볼륨 백업 정책을 추가한다.
4. 저장소를 받은 뒤 호스트 부트스트랩을 실행한다.

```bash
sudo bash scripts/oracle-bootstrap.sh
# docker 그룹 반영을 위해 SSH 재접속
```

스크립트는 편의 설치 스크립트가 아니라 Docker의 서명된 apt 저장소를 사용한다.
Ubuntu 24.04와 ARM64/x86_64는 Docker Engine의 공식 지원 대상이다.
[Docker Ubuntu 설치 공식 문서](https://docs.docker.com/engine/install/ubuntu/)

## 3. 1단계: Supabase DB 유지

`/opt/mazimi/.env.production`에서 다음을 설정한다.

```dotenv
DATABASE_MODE=external
DATABASE_URL=postgresql://postgres.<project-ref>:<URL_ENCODED_PASSWORD>@<session-pooler>:5432/postgres?sslmode=require
BENEFIT_CRAWLER_ENABLED=false
BENEFIT_LLM_ENABLED=false
PRE_DEPLOY_BACKUP=true
```

- 비밀번호의 `@`, `/`, `:`, `#`, `%`는 DSN 안에서 percent-encoding 한다.
- SQLx 장기 실행 서비스는 6543 transaction pooler가 아닌 direct/session
  연결의 5432를 사용한다.
- DB 연결 수는 session pooler의 `Pool Size` 안에 들어가야 한다. 넘으면 pooler가 새 연결을 거절하고
  API는 503을 답한다. 배포(백업, 마이그레이션)와 일회성 작업은 겹치지 않게 실행한다.

  | Pool Size | `API_DB_MAX_CONNECTIONS` | `WORKER_DB_MAX_CONNECTIONS` | `JOB_DB_MAX_CONNECTIONS` | 남는 연결 |
  |---|---|---|---|---|
  | 15 (compose 기본값) | 7 | 5 | 2 | 1: 마이그레이션, 백업, `psql` 중 하나 |
  | 30 | 20 | 5 | 2 | 3 |

  늘릴 때는 Supabase 대시보드에서 Pool Size를 먼저 올리고 그다음 환경 파일을 바꾼다. 줄일 때는 반대다.
  `.env.production`에 값이 있으면 compose 기본값보다 먼저 쓰인다.
- API는 시작할 때 자기 몫을 모두 열고 계속 유지한다. 배포 중에 자리가 없으면 한 개로 시작하고 5초마다
  나머지를 다시 연다. `DB_MIN_CONNECTIONS`는 worker와 마이그레이션도 읽으므로 이 용도로 쓰지 않는다.
- API는 연결을 `API_DB_ACQUIRE_TIMEOUT_SECS`(기본 3초)까지만 기다리고 `Retry-After`와 함께 503을 답한다.
  worker와 작업은 `DB_ACQUIRE_TIMEOUT_SECS`(기본 15초)를 쓴다.
- crawler와 LLM은 키가 존재해도 위 플래그가 `false`면 실행되지 않는다.
- 직접 수집은 관리자 승인, 허용 경로, 이용조건 검토, robots 사전검사가 모두
  유효한 도메인에만 별도로 열린다.

개인정보처리방침의 날짜는 코드 상수로 정한다. 현재 판은 2026-12-09 공고, 2026-12-13 시행이고,
앱 이용 기록 수집과 AI 비서 대화 학습도 2026-12-13 00:00 KST부터다. AI 비서 대화 기록은 시작 시점과
관계없이 마지막 활동 후 12개월 보관한다.

- 같은 날짜를 Rust 상수(`crates/core/src/privacy_policy.rs`), 앱 상수(`apps/mobile/constants/legal.ts`),
  트리거의 시작 시각(`record_behavior_event`를 마지막으로 정의한 마이그레이션 `20261213100001`),
  확인용 SQL(`scripts/sql/check-behavior-events-before-policy.sql`)이 함께 갖는다.
  `cargo test -p mazimi-core privacy_policy`(DB 없이 마이그레이션 시각까지 확인),
  `cargo test -p api --test api_tests events_wait_for_the_start`(테스트 DB 필요),
  `cd apps/mobile && node --test scripts/check-event-queue.cjs`가 서로 맞는지 확인한다.
- 방침을 바꾸면 시행일(`EFFECTIVE_DATE`와 앱의 `PRIVACY_POLICY`)만 바꾸고 수집과 학습의 시작 시각은
  두며, 시행 전이나 시행과 동시에 앱 공지로 알린다(방침 제16조). 시작 시각을 바꿔야 하면 적용된
  마이그레이션은 고치지 않고 새 마이그레이션으로 `record_behavior_event`를 다시 정의한다.
- 날짜를 바꾼 서버(API와 마이그레이션)를 앱 OTA보다 먼저 배포한다. 학습 동의 화면과 설정 토글은
  서버가 알려 주는 `available`을 따르므로 서버가 먼저 바뀌어야 열린다.

최초 배포:

```bash
cd /opt/mazimi
chmod +x scripts/*.sh
./scripts/deploy.sh
docker compose ps
curl -fsS "https://${DOMAIN}/api/health"
```

`deploy.sh`는 마이그레이션 직전 checksum 포함 백업을 만들고, migration
실패 시 애플리케이션 기동을 중단한다.

## 4. 운영 검증

DNS를 바꾸기 전에 임시 hosts 레코드나 OCI IP로 다음을 확인한다.

- `docker compose ps`: api, web, worker, caddy가 healthy/running
- `/api/ready`: DB 연결과 스키마 버전이 모두 일치하며 200
- `/admin/operations`: 미해결 운영 이벤트와 데이터 품질 이슈 확인
- `/admin/sources`: 변경·접근불가·재검증 기한 큐 확인
- 추천 미리보기: 하드 필터 Fail 제외, 정보 미입력 Unknown 유지
- `docker compose logs --tail=200 worker`: 예약 작업 panic/DB 오류 없음
- `docker stats`: 지속적인 OOM 또는 디스크 증가 없음

worker 이미지에는 다음 운영용 1회 실행 명령도 포함된다.

```bash
docker compose run --rm --no-deps worker seed-official-candidates
docker compose run --rm --no-deps worker revalidate-benefits
docker compose run --rm --no-deps worker renormalize-snapshots --limit 1000
docker compose run --rm --no-deps worker enrich-benefit-candidates
```

장기 실행 worker를 운영하지 않거나, 플랫폼에서 컨테이너를 주기적으로
기동하는 방식이 필요하면 systemd timer로 동일한 1회 작업을 등록할 수 있다.
저장소의 `scripts/systemd/mazimi-revalidate.{service,timer}`를 설치한 뒤
활성화한다. `Persistent=true`이므로 VM이 예약 시각에 꺼져 있었으면 부팅 후
한 번 보충 실행한다.

```bash
sudo install -m 0644 scripts/systemd/mazimi-revalidate.service /etc/systemd/system/
sudo install -m 0644 scripts/systemd/mazimi-revalidate.timer /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now mazimi-revalidate.timer
systemctl list-timers mazimi-revalidate.timer
sudo journalctl -u mazimi-revalidate.service -n 100 --no-pager
```

기본 Compose 구성에서는 `worker` 서비스가 singleton lease를 획득하고 내부
스케줄을 실행하므로 timer와 동시에 활성화하지 않는다. 둘을 함께 사용할
경우 중복 실행은 lease로 차단되지만, 운영에서는 한 가지 방식만 선택한다.

마지막 명령은 `BENEFIT_LLM_ENABLED=true`가 아니면 실행되지 않으며, 실행돼도
관리자 초안만 만들고 프로그램을 자동 공개하지 않는다.

### Caddy 메모리 한도 변경

이 Caddy는 다른 사이트도 함께 제공하므로, 다시 만들면 모든 사이트가 잠시
끊긴다. 한도는 실행 중인 컨테이너에 재시작 없이 적용한다. 메모리와 스왑
한도는 한 명령에 함께 적는다. 메모리만 적으면 Docker가 거절한다.

```bash
CADDY=$(docker compose ps -q caddy)
docker update --memory 1536m --memory-swap 3g "$CADDY"
docker inspect -f '{{.HostConfig.Memory}} {{.State.StartedAt}}' "$CADDY"
```

첫 값은 1610612736이고 시작 시각은 그대로여야 한다. 이 값은 컨테이너를
재시작해도 남는다.

`docker update` 뒤에도 Compose는 `compose.yml`의 설정이 바뀐 것으로 보아,
다음 `docker compose up -d`와 `scripts/deploy.sh`가 Caddy를 한 번 다시
만든다. 그 전에 다음 명령으로 확인한다(실제로 바꾸지 않는다).

```bash
docker compose --dry-run up -d api worker web caddy 2>&1 | grep -i caddy
```

`Recreate`가 나오면 사용자가 적은 시간에 배포하거나, 그 배포에서는 Caddy를
빼고 나머지만 올린다: `docker compose up -d --no-deps api worker web`.
`scripts/deploy.sh`와 같은 `--env-file`과 `-f` 옵션을 쓰고, 그 스크립트가 먼저
하는 빌드와 DB 마이그레이션은 직접 실행해야 한다. Caddy를 한 번
다시 만든 뒤에는 이 한도 때문에 또 만들지 않는다.

## 5. 알림과 백업

운영 이벤트는 웹훅과 무관하게 PostgreSQL에 남는다. Slack을 예로 들면 다음만
추가한다.

```dotenv
OPS_ALERT_WEBHOOK_URL=https://hooks.slack.com/...
OPS_ALERT_WEBHOOK_FORMAT=slack
OPS_ALERT_MIN_SEVERITY=warning
OPS_ALERT_DASHBOARD_URL=https://mazimi.kr/admin/operations
```

VM 내부 백업만으로는 VM 손실을 복구할 수 없다. `USE_S3=true`와 AWS CLI를
설정해 별도 저장소로 전송한다. OCI Object Storage는 S3 호환 API와 기존 S3
도구를 지원하므로 customer secret key와 전용 최소권한 정책을 사용한다.
[OCI Object Storage S3 호환 공식 문서](https://docs.oracle.com/en-us/iaas/Content/Object/Tasks/s3compatibleapi.htm)

OCI를 사용할 때 `S3_BUCKET=s3://<bucket>/<prefix>`와 함께
`S3_ENDPOINT_URL=https://<namespace>.compat.objectstorage.<region>.oci.customer-oci.com`을
설정하고, AWS CLI에는 OCI customer secret key를 별도 프로필로 넣는다.

```cron
0 3 * * * /opt/mazimi/scripts/backup.sh >> /var/log/mazimi-backup.log 2>&1
```

실제 사고로 데이터를 되돌려야 할 때만 다음 명령을 쓴다. **`.env.production`에 적힌 운영 DB를
백업 내용으로 덮어쓴다.**

```bash
make restore BACKUP=backups/wello_YYYYMMDD_HHMMSS.sql.gz
```

`WITHDRAWAL_NUMBERS_ENABLED`가 꺼져 있으면(기본값) 복원할 때 백업 뒤에 탈퇴한 회원이
되살아날 수 있다. 복원한 뒤 회원 문의 기록과 대조해 직접 삭제한다. 켜는 순서는 개인정보
처리방침 게시, `KAKAO_ADMIN_KEY` 설정, 스위치 순이다(`docs/ops-env.md`, Kakao unlink on
account deletion).

켜져 있으면 복원은 백업 뒤에 탈퇴한 회원을 다시 지운다. 탈퇴하면 회원 번호(무작위 UUID)가
`account_deletions`에 10일 동안 남고, `restore.sh`가 복원 직전 운영 DB의 이 기록을 옮겨
같은 트랜잭션에서 그 계정을 삭제한다. 운영 DB 자체를 잃어 빈 DB에 복원할 때는 이 기록도
마지막 백업까지만 있으므로, 그 백업 뒤에 탈퇴한 회원은 되살아난다. 이 경우
회원 문의 기록과 대조해 직접 삭제한다.

### 앱 이용 기록 처리 정지 요구

회원이 제14조 연락처로 앱 이용 기록의 처리 정지를 요구하면, 회원 번호를 확인한 뒤
한 트랜잭션으로 `INSERT INTO behavior_opt_outs (user_id) VALUES ('<회원 UUID>') ON CONFLICT DO NOTHING; DELETE FROM behavior_pseudonyms WHERE user_id = '<회원 UUID>';`를
실행한다. 그 회원의 기록은 가명 번호와 함께 지워지고(ON DELETE CASCADE), 이후
API와 트리거는 그 회원의 가명 번호도 기록도 만들지 않는다(마이그레이션
`20261209950001`). 날짜별 집계 건수는 회원을 알아볼 수 없어 그대로 둔다.

### AI 비서 학습 자료 (운영자 노트북)

학습 자료는 운영자 노트북에서 `scripts/agent-usage-export.sh`로 받는다. 스크립트는 ssh로 운영
서버에 접속해 API 이미지의 `agent-usage-export`를 돌린다. 접속 대상은 `MAZIMI_HOST`(ssh 대상,
기본 별칭 `mazimi-prod`), 서버의 배포 checkout은 `MAZIMI_HOST_DIR`(`compose.yml`과
`.env.production`이 있는 폴더, 기본 `/opt/mazimi`)로 바꾼다. 파일은 노트북의
`~/.mazimi/training-data`에만 두고, 선택 설치하는 매일 정리(`scripts/launchd/kr.mazimi.training-prune.plist`)의
기록은 그 밖의 `~/.mazimi/logs/training-prune.log`에 남는다(정리할 때마다 256 KiB 아래로 자른다).

## 6. DNS 컷오버와 롤백

컷오버 하루 전 TTL을 300초로 낮춘다. Oracle 환경 검증이 끝난 뒤 A 레코드를
바꾸고 다음을 30분 이상 관찰한다.

- 5xx, 로그인 실패, DB pool 오류
- worker 운영 이벤트 신규 발생
- 응답 시간과 메모리
- 관리자 출처/품질 큐 수치

롤백 조건은 API health 연속 실패, 로그인 불가, 쓰기 실패, 예상하지 못한 대량
비공개다. 이 경우 DNS를 이전 주소로 되돌리고 Oracle의 API/worker를 중지해
두 환경이 동시에 쓰지 않게 한다. 같은 외부 Supabase DB를 유지하면 데이터
역복사 없이 컴퓨팅만 롤백할 수 있다.

## 7. 2단계: DB까지 Oracle로 이동

옮길 때 새 VM의 빈 DB에 백업을 복원하고, 6번의 비교가 원본과 맞은 뒤에만 서비스를 전환한다.

1. 기존 환경에서 `scripts/backup.sh`로 checksum 포함 최종 이전 후보를 만든다.
2. 쓰기 가능한 API와 worker를 중지한다.
3. 한 번 더 최종 백업을 만들고 파일과 `.sha256`을 Oracle VM으로 전송한다.
4. Oracle `.env.production`을 `DATABASE_MODE=local`로 바꾸고 `deploy.sh`로 빈
   PostgreSQL과 현재 이미지를 준비한다.
5. `scripts/restore.sh <backup>`으로 복원한다. 스크립트는 대상의 안전 백업,
   checksum 확인, 현재 SQLx 스키마 적용, `public` 애플리케이션 데이터의
   단일 트랜잭션 교체를 수행한다.
6. 프로그램/브랜드/탐색대상/사용자 수와 `_sqlx_migrations`를 원본과 비교한다.
7. 최소 24시간 안정화 전까지 원본 Supabase 프로젝트와 최종 백업을 삭제하지
   않는다.

DB를 VM에 둘 때는 `pgdata` 볼륨을 별도 Block Volume에 두고, 5432를 외부에
공개하지 않는다. RPO는 마지막 외부 백업 시각, RTO는 새 VM 준비 + restore
실측 시간으로 정의하고, 옮길 때 복원에 걸린 시간과 6번의 비교 결과를 기록한다.
