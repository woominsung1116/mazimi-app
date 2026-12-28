# Mazimi Oracle Cloud 운영 런북

이 문서는 Oracle Cloud VM에서 API, 웹, worker, PostgreSQL을 운영하는 구성과
실행 순서, 롤백 기준을 정한다. 운영 DB는 2026-12-28부터 VM의 compose `db`
서비스(PostgreSQL 17)다.

## 1. 목표 구성

```text
Internet → OCI NSG (22/80/443만) → Caddy → Web / API
                                      └── Worker (외부 포트 없음)
API / Worker ── compose 내부망 ── PostgreSQL 17 (외부 포트 없음)
백업 ──────────────── VM 디스크와 OCI Object Storage
```

2026-12-28에 확인한 운영 구성은 VM과 DB, 백업 저장소가 모두 `ap-osaka-1`(일본)에 있다. DB 백업은 매일 VM의 `/opt/mazimi/backups`와 OCI Object Storage에 만들고 7일이 지나면 지운다(`mazimi-backup.timer`). 개인정보처리방침 제6조의 국외 이전 항목이 이 구성을 기준으로 하므로, 리전이나 백업 위치를 바꾸면 방침도 함께 고친다.

운영 계정은 카드가 등록된 Pay As You Go 요금제다(시작일 2026-07-01, 2026-12-28 콘솔에서 확인). 운영 VM은 2026-07-13에 4 OCPU와
24GB로 만들었고, 2026년 7월부터 12월 28일까지 매달 비용이 SGD 0.00이며 청구서도 없다. 11월에는 A1을 2,880 OCPU 시간과 17,280GB 시간,
10월에는 2,976 OCPU 시간과 17,856GB 시간 썼는데 모두 0으로 계산됐다. 계정 공지에도 조치 요청이 없다. 비용을 쓰지 않는 것이
원칙이므로 A1 VM은 이 한 대만 두고 사양을 늘리지 않는다.

Oracle 공식 단가표(2026-12-10 갱신)에서 Pay As You Go의 A1은 월 3,000 OCPU 시간과 18,000GB 시간까지 0달러이고, 넘은 만큼 OCPU 시간당
0.01달러와 GB 시간당 0.0015달러다. 운영 VM은 31일 내내 켜도 2,976 OCPU 시간과 17,856GB 시간이라 무료 구간 안에 있다. Always Free
문서의 2 OCPU와 12GB는 이 단가표와 다르며, 운영 계정은 단가표대로 0으로 계산되고 있다. 2026-12-28에 찾아본 이용자 글에서는
Pay As You Go 계정의 4 OCPU와 24GB가 2026년 7월에 0원이었다는 실측이 있으나, 새 한도가 이 요금제에도 적용된다는 지원팀 답변을 받았다는
글도 있어 앞으로도 무료라고 보장할 수 없다. 2 OCPU와 12GB는 두 기준에서 모두 무료다. 4 OCPU와 24GB에 문서의 한도가 적용되면 31일인 달에
약 28달러가 나온다. 자동 차단은 이때 VM을 중지하므로, 사용자를 받기 전에 VM을 줄일지 요금을 감수할지 정해야 한다. 2026-12-28에
줄여 보았을 때 fault domain 1, 2, 3에서 모두 `Out of host capacity`로 거부됐으므로, VM을 손으로 중지하면 다시 켜지지 않을 수 있다.

Oracle에는 청구 금액을 막는 기능이 없고 예산은 알림만 보낸다. 그래서 유료 자원 생성은 quota로 막고, 나머지는 VM의 자동 차단이 막는다.
2026-12-28에 quota policy로 유료 자원을 만들지 못하게 했다.
`no-extra-cost`는 A1을 4 OCPU와 24GB, 블록 스토리지를 200GB로 제한하고 다른 종류의 VM을 막는다. A1은 `-count`와 `-regional-count`를 둘 다 적어야 하며,
하나만 적으면 운영 VM의 크기 변경이나 재시작도 막힐 수 있다. `no-extra-cost-other`는 DB,
로드밸런서, File Storage를 막고 Object Storage를 무료 구간인 10GB로 제한한다. 제한을 건 뒤 DB 백업 업로드가 성공하는 것을 확인했다.
비용이 SGD 0.01을 넘으면 예산 `zero-cost-alert`가 계정 메일로 알린다. 새 자원이 필요하면 단가표의 무료 구간을 먼저 확인하고 quota를 고친다.

quota로 막지 못하는 외부 전송과 단가 변경은 `mazimi-cost-guard.timer`가 막는다. 10분마다 이번 달 외부 전송량을 세고, 8TB를 넘으면
SSH를 뺀 외부 연결을 다음 달까지 끊는다(무료 한도 10TB). 한 시간마다 공식 단가표와 이번 달 비용을 읽어, 줄어든 무료 시간이 곧
끝나거나 비용이 0보다 큰 상태가 두 번 이어지면 VM을 중지한다. 단가표나 비용을 읽지 못하면 중지하지 않고 서비스가 실패로 남는다.
비용 집계가 늦으면 그 사이의 요금은 나올 수 있다. VM이 중지되면 마지미와 같은 VM의 다른 서비스가 모두 멈추고, Osaka에 자리가 없으면
다시 켜지지 않을 수 있다. 디스크의 데이터는 남는다.

- 코드는 `scripts/cost-guard.py`이고 서버에는 `/usr/local/sbin/mazimi-cost-guard`로 설치했다. 고치면 다시 설치해야 한다.
- 권한은 IAM policy `mazimi-cost-guard`가 준다. 이 VM만 비용을 조회하고 자기 자신을 중지할 수 있다. VM 안의 컨테이너도 같은 권한을 쓸 수 있다.
- 점검은 `sudo mazimi-cost-guard --check`로 한다. 권한과 규칙만 확인하고 아무것도 끊거나 중지하지 않는다.
- VM이 갑자기 중지됐다면 콘솔의 Cost Analysis를 먼저 본다. 켠 뒤에도 비용이 있으면 약 한 시간 뒤 다시 중지되므로, 계속 켜 두려면
  `sudo systemctl disable --now mazimi-cost-guard.timer`로 끈다.
- 외부 연결을 되돌리려면 타이머를 끈 뒤 `sudo nft delete table inet mazimi_cost_guard`를 실행한다.

단가표: https://apexapps.oracle.com/pls/apex/cetools/api/v1/products/?partNumber=B93297&currencyCode=USD
https://docs.oracle.com/en-us/iaas/Content/FreeTier/freetier_topic-Always_Free_Resources.htm

OCI는 서브넷 전체보다 VNIC 단위로 적용하기 쉬운 Network Security Group을
권장한다. VM에는 22번을 관리자 IP에만, 80/443만 전체에 공개한다. 5432는
Compose에서 호스트 포트로 게시하지 않으며 NSG에도 열지 않는다.
[OCI 네트워크 보안 공식 문서](https://docs.oracle.com/en-us/iaas/Content/Network/Concepts/securitylists.htm)

## 2. VM 준비

1. Ubuntu 24.04 LTS 플랫폼 이미지를 사용한다. Ubuntu 이미지의 기본 SSH
   사용자는 `ubuntu`다.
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

## 3. 운영 설정

운영 서버는 `DATABASE_MODE=local`이고 `DATABASE_URL`은 `db:5432`를 가리킨다. 아래 DB 주소는 외부 DB를 쓸 때만
해당한다.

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

AWS CLI 없이 OCI Object Storage에 올리려면 쓰기 전용 사전 인증 요청(PAR)을 만들어 `BACKUP_UPLOAD_URL`에
넣는다. 이 주소로는 백업을 읽거나 지울 수 없고, 업로드가 실패하면 백업 작업이 실패로 끝난다. PAR에는
만료일이 있으므로 만료 전에 새 주소로 바꾼다.

2026-12-28에 `ap-osaka-1`에 비공개 버킷 `mazimi-db-backup`을 만들고 PAR `mazimi-server-write-only`를
운영 서버에 넣었다. PAR는 2028-01-05에 만료된다. 올린 백업은 수명 주기 규칙 `delete-after-7-days`가 7일 뒤에
지우며, 이 규칙에 필요한 권한은 IAM 정책 `mazimi-backup-lifecycle`이 이 버킷에만 준다. 개인정보처리방침
제3조가 백업을 최대 8일 보관한다고 알리므로 기간을 늘리려면 방침도 고친다.

OCI를 사용할 때 `S3_BUCKET=s3://<bucket>/<prefix>`와 함께
`S3_ENDPOINT_URL=https://<namespace>.compat.objectstorage.<region>.oci.customer-oci.com`을
설정하고, AWS CLI에는 OCI customer secret key를 별도 프로필로 넣는다.

```cron
0 3 * * * /opt/mazimi/scripts/backup.sh >> /var/log/mazimi-backup.log 2>&1
```

월 1회는 운영 DB가 아닌 임시 DB에 실제 복구한다. 단순히 백업 파일 존재만
확인한 것은 복구 훈련이 아니다.

```bash
make restore BACKUP=backups/wello_YYYYMMDD_HHMMSS.sql.gz
```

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
두 환경이 동시에 쓰지 않게 한다. DB가 VM에 있으므로 다른 서버로 되돌릴 때는
최신 백업을 그 서버에 먼저 복구한다.

## 7. 운영 DB

2026-12-28 11:22-11:24(KST)에 Supabase(서울, 무료 요금제)의 DB를 VM으로 옮겼다. API가 멈춘 시간은 약 2분이다.
132개 테이블 301,226행의 건수가 원본과 같았고, 3,000행 이하인 113개 테이블은 내용의 해시까지 같았다. 백업에서
제외하는 `ingestion_items`는 비어 있다. 매일 백업이 한 달에 약 7.3GB를 읽어 Supabase 무료 전송량 5GB를 넘는
것이 옮긴 이유 가운데 하나다.

- DB 데이터는 `mazimi_pgdata` 볼륨에 PostgreSQL 17 형식으로 있다. `compose.yml`의 `db` 이미지를 16으로 되돌리면
  DB가 켜지지 않는다. 배포하는 버전의 `compose.yml`이 `postgres:17-alpine`인지 먼저 확인한다.
- 5432는 외부에 공개하지 않는다. 직접 조회할 때는 VM에서 `docker exec -it mazimi-db-1 psql -U wello -d wello`를 쓴다.
- 옮기기 전 접속 값은 VM의 `/opt/mazimi/.env.supabase-rollback`에 있다. Supabase 프로젝트를 지우면 이 파일도 지운다.
- `docker compose down -v`는 DB 볼륨을 지우므로 운영 서버에서 쓰지 않는다.

복구 순서는 다음과 같다.

1. `mazimi-watchdog.timer`와 API, worker를 멈춘다.
2. VM의 `backups/`나 OCI 버킷에서 백업과 `.sha256`을 준비한다. 서버에 넣은 PAR는 쓰기 전용이라 버킷의 파일은
   OCI 콘솔에서 받는다.
3. `scripts/restore.sh <backup>`으로 복구한다. 대상의 안전 백업, checksum 확인, SQLx 스키마 적용, `public`
   데이터의 단일 트랜잭션 교체를 차례로 한다.
4. API와 worker, `mazimi-watchdog.timer`를 켜고 `/ready`와 주요 테이블 건수를 확인한다.

최대 데이터 손실은 마지막 백업 이후 하루다. 데이터 복구는 2026-12-28 훈련에서 스키마 3초, 데이터 21초, 통계
갱신 5초가 걸렸다.
