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
백업 ──────────────── 암호화해서 서버 밖 저장소 (기본값 꺼짐, 5장)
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
sudo ./scripts/deploy.sh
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

### 같은 서버의 다른 사이트

Caddy는 같은 서버에 있는 다른 프로젝트의 사이트도 내보낸다. 그 설정은 서버의 `infra/caddy/host/*.caddy`에만
두고 저장소에 커밋하지 않는다(git이 무시한다. 비어 있어도 된다). 파일에는 사이트 블록만 넣는다. 맨 위
`{ ... }` 전역 설정이 있으면 Caddy가 전체 설정을 거부한다. 저장소의 Caddyfile은 고치지 않는다. 고친
상태에서는 `deploy.sh`가 멈춘다. 그 프로젝트의 설치 스크립트가 Caddyfile 끝에 덧붙인다면 이 폴더에 쓰도록 바꾼다.

`deploy.sh`는 빌드 전에 이 폴더까지 포함한 전체 설정을 검사하고, 지금 도는 사이트가 하나라도 빠지면 멈춘다.
다른 프로젝트의 서버가 꺼져 있는 것은 배포를 막지 않는다. api, worker, web, Caddy에 손으로 연결한 외부
네트워크는 배포와 자동 롤백 뒤에 다시 연결한다. `compose.team.yml`이 web에 주는 네트워크는 Compose가 맡는다.

#### 한 번만: Caddyfile에 덧붙인 사이트 옮기기

이 폴더가 들어온 버전을 처음 배포할 때 배포와 함께 한 번에 한다. 배포가 Caddy 컨테이너를 다시 만들어 **이
서버의 모든 사이트가 잠깐 끊긴다. 시험에서는 0.4초였다**(열린 연결이 있으면
최대 10초 기다린 뒤 다시 뜬다). 마지미는 배포 때마다 새 API가 준비될 때까지 502를 답한다(시험에서
15~20초, 실제 API는 더 걸릴 수 있다). 인증서는
`caddy_data` 볼륨에 있어 그대로 쓴다. 시작부터 끝까지 Caddy를 다시 시작하지 않고, `docker compose down`이나
볼륨 삭제를 하지 않는다. `SITES`에는 다른 프로젝트까지 모든 사이트의 주소를 쓴다.
코드가 200일 필요는 없다. 키가 필요한 사이트의 401처럼 전과 후가 같으면 된다.

```bash
sudo -i
cd /opt/mazimi
C="docker compose --env-file .env.production -f compose.yml"
SITES="https://<우리 주소>/api/ready https://<앱 주소>/ https://<다른 사이트>/healthz ..."
check() { for u in $SITES; do echo "$u $(curl -s -o /dev/null -m 10 -w '%{http_code}' "$u")"; done; }
check | tee /root/sites.before

# 1. 덧붙인 줄만 꺼낸다. 마지막 줄이 "같음"을 출력해야 계속한다.
cp -p infra/caddy/Caddyfile /root/Caddyfile.before
git show HEAD:infra/caddy/Caddyfile > /root/Caddyfile.git
tail -n +$(($(wc -l < /root/Caddyfile.git) + 1)) /root/Caddyfile.before > /root/other-sites.caddy
cat /root/Caddyfile.git /root/other-sites.caddy | cmp - /root/Caddyfile.before && echo 같음

# 2. 저장소 파일을 되돌리고 새 버전을 받은 뒤, 꺼낸 줄을 새 폴더에 둔다.
git restore infra/caddy/Caddyfile
git pull --ff-only origin main
install -m 644 /root/other-sites.caddy infra/caddy/host/other-sites.caddy

# 3. 전체 설정을 검사한다. "Valid configuration"이 나와야 한다.
$C run --rm --no-deps caddy caddy validate --config /etc/caddy/Caddyfile

# 4. 배포한다. Caddy를 다시 만들고, 새 설정을 읽힌다.
./scripts/deploy.sh

# 5. 모든 사이트가 전과 같은 코드를 준다. 다르면 아래의 되돌리기를 한다.
check | diff /root/sites.before - && echo 모두 같음
```

되돌리기: 옮기기 전 파일에는 모든 사이트가 있고 `host/`를 읽지 않으므로 그 파일 하나로 돌아간다. 4번 전이면
첫 줄만 하면 된다. 돌고 있는 Caddy는 아직 아무것도 바뀌지 않았다. 4번의 `deploy.sh`가 도중에 죽었으면(kill -9,
서버 재부팅) 되돌리기 전에 `./scripts/deploy.sh`를 다시 실행하고 5번을 확인한다. 그것으로 대개 끝난다.

```bash
cp /root/Caddyfile.before infra/caddy/Caddyfile
$C up -d --no-deps --no-recreate caddy    # 멈춰 있을 때만 켠다
$C exec caddy caddy reload --config /etc/caddy/Caddyfile
check | diff /root/sites.before -
```

되돌린 동안에는 `deploy.sh`가 멈춘다. 502가 나오면 Caddy가 그 프로젝트의 네트워크에 연결됐는지 본다
(`docker network connect <네트워크> $($C ps -q caddy)`).

worker 이미지에는 다음 운영용 1회 실행 명령도 포함된다.

```bash
docker compose run --rm --no-deps worker seed-official-candidates
docker compose run --rm --no-deps worker revalidate-benefits
docker compose run --rm --no-deps worker renormalize-snapshots --limit 1000
docker compose run --rm --no-deps worker enrich-benefit-candidates
```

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
OPS_ALERT_DASHBOARD_URL=https://${DOMAIN}/admin/operations
```

메일은 `OPS_ALERT_EMAIL_TO`, `SMTP_USERNAME`, `SMTP_PASSWORD`(앱 비밀번호)를 넣는다. 아래 표의
외부 감시 주소까지 **모두 넣은 뒤** worker를 한 번 다시 만들고 시험 메시지를 보낸다. worker는
시작할 때의 설정만 쓴다.

```bash
cd /opt/mazimi
sudo docker compose --env-file .env.production -f compose.yml up -d --no-build --no-deps worker
sudo ./scripts/ops-notify.sh test
```

시험은 채널마다 성공과 실패를 알려 주고, 채널이 하나도 없으면 실패로 끝난다.

### 서버가 멈춘 것을 아는 방법

서버 안의 알림은 서버가 죽으면 나가지 않는다. 정해진 시간 안에 호출이 없으면 알려 주는 외부
감시 서비스에서 주소 두 개를 만들어 넣는다. 주소는 비밀값이다.

| 설정 | 누가 부르나 | 끊기면 |
|---|---|---|
| `OPS_HOST_HEARTBEAT_URL` | 감시 타이머가 5분마다, api·worker·web·caddy가 모두 정상일 때만 | 서버, Docker, 서비스 중 하나가 멈춤 |
| `OPS_WORKER_HEARTBEAT_URL` | worker가 5분마다, DB를 쓸 수 있을 때만 | worker 또는 DB가 멈춤 |

두 신호 모두 서버에서 나간다. 도메인, 인증서, 외부 접속은 `/api/ready`를 밖에서 여는 감시로 따로 본다.

### 서버 타이머

`deploy.sh`가 `scripts/systemd`의 타이머를 모두 설치한다. root가 아니면 설치하지 못하고 경고하므로
`sudo bash scripts/install-timers.sh`를 실행한다. 백업, 정리, 감시 타이머는 항상 켠다. 서식 작성과
신청 감시 타이머는 사람이 끈 상태면 그대로 둔다. 타이머 작업이 실패하면 `mazimi-failure@`가 운영
이벤트를 열고 알림을 보내며, 다음에 성공하면 닫힌다. 감시 타이머가 서비스를 다시 시작해도 알림이
간다. `systemctl list-timers 'mazimi-*'`로 확인한다.

### 서버 밖 백업

VM 내부 백업만으로는 VM 손실을 복구할 수 없다. `OFFSITE_BACKUP_TARGET`을 정하면 `backup.sh`가 DB
백업과 `.env.production`을 age 공개키로 암호화해 서버 밖에 둔다. 체크섬 파일은 암호화하지 않는다.
복사가 켜져 있는데 실패하면 스크립트가 3으로 끝나고 알림이 간다. 서버 안의 백업은 그대로 남고,
배포는 경고만 하고 계속한다. 업로드는 모두 합쳐 10분까지 기다린다. 마지막 성공 시각은 매일 요약에 나오고, 30시간 넘게 성공이 없으면
운영 이벤트가 열린다.

개인정보처리방침은 백업 장소로 오라클 오사카 리전만, 보관 기간으로 최대 8일을 적고 있다. 다른
회사나 리전을 쓰려면 방침을 먼저 바꾸고 알린다.

1. 운영자 컴퓨터에서 `age-keygen -o mazimi-backup.key`를 실행한다. 비밀키 파일은 비밀번호 관리자와
   두 번째 사람에게 맡기고 서버에는 두지 않는다. 이 키가 없으면 서버 밖 백업을 열 수 없다.
2. 서버에 `sudo apt-get install age`를 실행한다.
3. Oracle Cloud 오사카 리전의 Object Storage에 비공개 버킷을 만든다.
   - **이름이 `wello_`로 시작하고 7일이 지난 객체를 지우는 수명 주기 규칙을 반드시 만든다.** 서버는
     이 저장소의 파일을 지울 수 없다. 규칙에는 저장소 서비스에 주는 정책 권한이 필요하다.
   - `settings/`는 이 규칙에 넣지 않는다. `.env.production`의 암호화 사본이 달마다 한 개씩 있고
     회원 정보는 없다. 서버가 죽은 지 7일이 지나도 새 서버를 만들려면 이것이 필요하다.
   - 버킷에 객체 쓰기만 되는 사전 인증된 요청(PAR)을 만든다. 서버는 예전 백업을 읽거나 지울 수
     없다. PAR의 만료일을 적어 둔다. 그날부터 업로드가 실패한다.
   - 공식 문서: [수명 주기 규칙](https://docs.oracle.com/en-us/iaas/Content/Object/Tasks/usinglifecyclepolicies.htm),
     [사전 인증된 요청](https://docs.oracle.com/en-us/iaas/Content/Object/Tasks/usingpreauthenticatedrequests.htm)
4. PAR 주소를 `OFFSITE_BACKUP_TARGET`에, 공개키(`age1...`)를 `OFFSITE_BACKUP_AGE_RECIPIENT`에 넣고
   `sudo ./scripts/backup.sh`를 한 번 실행해 0으로 끝나는지 본다.
5. 저장소와 따로, `.env.production`을 같은 공개키로 암호화한 파일을 비밀번호 관리자에 넣는다. 지금 한 번,
   그리고 설정을 바꿀 때마다 한다. 아래 명령은 운영자 컴퓨터에서 돌린다.
   `ssh <서버> 'sudo cat /opt/mazimi/.env.production' | age -r age1... -o mazimi-settings.age`

**서버가 죽으면 7일 안에 마지막 `wello_` 백업을 내려받는다.** 그 뒤에는 규칙이 마지막 백업까지 지운다.
받은 회원 정보도 복구가 끝나면 지운다. 방침의 8일 약속은 이 사본에도 적용된다.

되살릴 때는 `.age` 파일과 `.sha256` 파일을 받아 비밀키가 있는 곳에서 푼다.

```bash
age -d -i mazimi-backup.key -o wello_YYYYMMDD_HHMMSS.sql.gz wello_YYYYMMDD_HHMMSS.sql.gz.age
age -d -i mazimi-backup.key -o .env.production settings_YYYYMM.env.age
```

### 사고 때 복구

실제 사고로 데이터를 되돌려야 할 때만 다음 명령을 쓴다. **`.env.production`에 적힌 운영 DB를
백업 내용으로 덮어쓴다.** 스크립트가 덮어쓸 DB의 주소와 이름을 먼저 보여 준다.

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

복구가 중간에 실패하면 서비스는 멈춘 채로 남고 감시 타이머도 다시 켜지 않는다
(`backups/.restore-in-progress`).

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
