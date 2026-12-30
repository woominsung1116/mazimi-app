# Mazimi 배포 가이드

전체 흐름: Oracle Cloud VM 생성 → DNS 설정 → Docker 설치 → 코드 배포 → SSL 자동 발급

---

## 1. Oracle Cloud VM 생성

운영 대상은 **Oracle Cloud Infrastructure(OCI) Compute**로 정한다. 무료 사용
가능 여부, 홈 리전 제한, 인스턴스 재고는 시점과 계정에 따라 달라질 수 있으므로
[OCI Free Tier 공식 문서](https://docs.oracle.com/iaas/Content/FreeTier/freetier.htm)와
실제 콘솔 표시를 기준으로 선택한다.

권장 운영 구성은 다음과 같다.

- Oracle VM: Caddy, Web, API, worker
- PostgreSQL 17: VM의 compose `db` 서비스(운영 구성은 `docs/oracle-runbook.md` 7장)
- VM 아키텍처: Ampere A1이면 ARM64, 일반 Compute면 x86_64
- 메모리: 외부 Supabase 사용 기준 최소 2 GB, 여유 있게 4 GB 이상 권장

1. OCI 콘솔에서 Compute Instance를 생성한다.
2. Image는 Ubuntu 24.04 LTS를 선택한다.
3. SSH 공개 키를 등록하고 공인 IP를 할당한다.
4. VCN Security List 또는 Network Security Group에서 TCP 22, 80, 443과
   UDP 443 인바운드만 허용한다.
5. 생성된 공인 IP를 DNS A 레코드에 사용한다.

저장소의 Docker 이미지는 ARM64와 x86_64 모두에서 대상 서버 아키텍처에 맞춰
직접 빌드한다. 저사양 VM에서는 최초 Rust 이미지 빌드가 오래 걸릴 수 있다.

---

## 2. 도메인 연결 (DNS A 레코드)

DNS 공급자(가비아, Cloudflare 등)에서 아래 레코드를 추가한다.

| 유형 | 이름 | 값 | TTL |
|------|------|----|-----|
| A | `@` (또는 `mazimi.kr`) | VPS IP | 300 |
| A | `www` | VPS IP | 300 |

Cloudflare 사용 시 **Proxy(오렌지 구름)를 OFF** 하고 DNS-only(회색 구름)로 설정해야 Caddy가 Let's Encrypt TLS 챌린지를 처리할 수 있다.

전파 확인:
```bash
dig mazimi.kr +short
# VPS IP가 반환되면 준비 완료
```

---

## 3. SSH 접속 + 서버 초기 설정

```bash
ssh ubuntu@<ORACLE_VM_IP>

# 시스템 업데이트
apt update && apt upgrade -y

# 방화벽 설정
ufw allow 22/tcp   # SSH
ufw allow 80/tcp   # HTTP (Caddy)
ufw allow 443/tcp  # HTTPS (Caddy)
ufw allow 443/udp  # HTTP/3 (QUIC)
ufw --force enable
ufw status
```

---

## 4. Docker 설치

```bash
# 저장소의 재현 가능한 부트스트랩 사용
git clone https://github.com/woominsung1116/mazimi-app.git /tmp/mazimi-bootstrap
sudo bash /tmp/mazimi-bootstrap/scripts/oracle-bootstrap.sh
# docker 그룹 반영을 위해 SSH 재접속

# 버전 확인
docker version
docker compose version
```

---

## 5. Git clone + 환경변수 설정

```bash
# bootstrap이 준비한 프로젝트로 이동
cd /opt/mazimi

# 환경변수 파일 생성
cp .env.production.example .env.production
nano .env.production   # 또는 vim
```

`.env.production`에서 반드시 변경해야 하는 항목:

| 변수 | 설명 | 예시 |
|------|------|------|
| `DOMAIN` | 실제 도메인 | `mazimi.kr` |
| `DATABASE_URL` | PostgreSQL DSN | `postgres://wello:pw@db:5432/wello` |
| `DATABASE_MODE` | `local` 또는 `external` | `external` |
| `DB_PASSWORD` | PG 비밀번호 | openssl rand -base64 32 |
| `JWT_SECRET` | Axum JWT 키 | openssl rand -base64 48 |
| `KAKAO_CLIENT_ID` | 카카오 REST API 키 | Kakao Developers 콘솔 |
| `KAKAO_CLIENT_SECRET` | 카카오 Client Secret | Kakao Developers 콘솔 |

deploy.sh가 `CHANGE_ME` 플레이스홀더를 감지하면 자동으로 secrets를 생성한다.

---

## 6. deploy.sh 실행

```bash
cd /opt/mazimi
chmod +x scripts/deploy.sh scripts/backup.sh

sudo ./scripts/deploy.sh   # root가 아니면 서버 타이머를 설치하지 못한다
```

스크립트가 자동으로 수행하는 작업:
1. Docker / openssl 설치 여부 확인
2. `.env.production` 없으면 example에서 복사
3. `CHANGE_ME` 플레이스홀더 → openssl로 자동 생성
4. `docker compose build --parallel`
5. DB 헬스체크 후 SQLx 마이그레이션 실행
6. 전체 서비스 기동 (`docker compose up -d`)
7. API DB·스키마 readiness 검증 (`/ready`)
8. 배포 완료 URL 출력

---

## 7. SSL 자동 발급 (Caddy)

Caddy는 HTTPS 첫 요청 시 Let's Encrypt에서 TLS 인증서를 자동 발급한다. 별도 설정 불필요.

- 인증서 저장 위치: `caddy_data` Docker volume
- 자동 갱신: Caddy가 만료 30일 전 자동 갱신
- www → apex 리다이렉트: Caddyfile에 설정됨

**확인 방법:**
```bash
# Caddy 로그에서 인증서 발급 확인
docker compose -f /opt/mazimi/compose.yml logs caddy | grep -i "certificate"

# HTTPS 응답 확인
curl -I https://mazimi.kr
```

---

## 8. 모니터링 확인

### 서비스 상태
```bash
make status
# 또는
docker compose -f /opt/mazimi/compose.yml ps
```

### 로그 실시간 확인
```bash
make logs
# 특정 서비스만
docker compose -f /opt/mazimi/compose.yml logs -f api
docker compose -f /opt/mazimi/compose.yml logs -f web
```

### 헬스 엔드포인트
```bash
curl https://mazimi.kr/api/health
# {"status":"ok"}
```

### 리소스 사용량
```bash
docker stats
```

### 기업 혜택 재검증 워커

`worker`는 AI가 아니라 DB 작업과 정기 작업을 수행하는 Rust 백그라운드
프로세스다. 외부에 포트를 열지 않고 Docker Compose가 `unless-stopped` 정책으로
계속 실행한다.

```bash
# 실행 및 헬스 상태
docker compose ps worker

# 재검증/변경 감지 로그
docker compose logs -f --tail=200 worker

# 스케줄을 기다리지 않고 1회 실행
docker compose run --rm --no-deps worker revalidate-benefits
```

운영 동작은 다음과 같다.

1. 승인된 공식 출처를 6시간마다 확인 대상으로 조회한다.
2. 본문 해시가 달라지면 연결된 혜택을 즉시 비공개하고 관리자 검토 큐로 보낸다.
3. 리다이렉트 이탈, 404/410, 접근 차단은 즉시 보류한다.
4. 일시적 네트워크 실패는 재시도하고 연속 3회 실패하면 보류한다.
5. 검증 기한과 72시간 유예를 모두 넘긴 출처도 자동으로 보류한다.
6. 관리자가 변경 없음/내용 갱신/종료 중 하나로 처리하면 감사 이력을 남기고,
   모든 연결 출처가 정상인 혜택만 다시 공개한다.

`BENEFIT_CRAWLER_ENABLED=false`가 기본값이다. 이 상태에서도 오래된 혜택의
자동 보류는 계속 작동한다. 직접 페이지 접근은 해당 도메인의 이용약관,
robots 정책, 허용 경로와 내부 승인이 모두 확인된 뒤에만 도메인별로 활성화한다.

---

## 9. 자동 백업

`deploy.sh`가 매일 백업 타이머를 포함한 서버 타이머를 설치한다. 서버 밖 백업, 알림, 복구는
[oracle-runbook.md](oracle-runbook.md) 5장에 있다. cron에 같은 백업을 또 넣지 않는다.

수동 백업:
```bash
make backup
# 또는
./scripts/backup.sh
```

백업·복구는 애플리케이션용 로컬 DB 이미지와 분리된 PostgreSQL 17
클라이언트 컨테이너를 사용한다. 로컬 DB 이미지도 17이다. 17에서 만든 백업은
16에 복구되지 않는다. 외부 DB를 쓰고 그 메이저 버전이 바뀌면 `POSTGRES_CLIENT_IMAGE`와
로컬 DB 이미지도 같은 버전 이상으로 올린다.

백업에는 Supabase가 관리하는 내부 스키마·전용 확장을 넣지 않고 `public`
애플리케이션 데이터만 저장한다. 복구 시 현재 코드의 SQLx 마이그레이션으로
스키마를 먼저 만든 후, 같은 트랜잭션 안에서 기존 앱 데이터를 비우고 백업
데이터를 넣는다. 이 방식으로 Supabase 백업을 일반 PostgreSQL 기반 Oracle
환경에도 복구할 수 있으며 `_sqlx_migrations`는 현재 배포 버전을 유지한다.

백업은 서버와 Object Storage에 7일 동안 남는다. 비워도 잃는 것이
없는 테이블은 데이터를 빼고 백업하며, 목록과 이유는 `scripts/backup.sh`의
`EXCLUDED_TABLE_DATA` 한 곳에만 둔다. 배포 전 백업은 적용할 마이그레이션이
있거나, 마이그레이션 원장을 읽지 못했거나, 최근
`PRE_DEPLOY_BACKUP_MAX_AGE_HOURS`(기본 26시간) 안의 백업이 없을 때만
만든다.

백업 파일 위치: `/opt/mazimi/backups/wello_YYYYMMDD_HHMMSS.sql.gz`

### 로컬 DB를 PostgreSQL 17로 옮기기

PostgreSQL 16이 만든 볼륨은 17이 열지 못한다. `db` 컨테이너는 이유를 로그에 적고 시작하지 않으며
볼륨은 바꾸지 않는다. 개발용 데이터를 버려도 되면 `docker compose -f compose.dev.yml down -v`로
볼륨을 지우고 다시 시작한다. 두 compose 파일의 프로젝트 이름이 같아 운영 서비스까지 멈추므로 운영
서버에서는 이 명령을 쓰지 않는다. 데이터를 지켜야 하면(`DATABASE_MODE=local`) 다음 순서로 옮긴다.

```bash
C="docker compose --env-file .env.production -f compose.yml"
mkdir -p backups && touch backups/.restore-in-progress   # 감시 타이머가 다시 켜지 않게 한다. restore.sh가 지운다
$C stop api worker web
LOCAL_POSTGRES_IMAGE=postgres:16-alpine $C up -d db
./scripts/backup.sh                       # 파일 이름을 적어 둔다
$C rm -sf db
# 예전 볼륨은 지우지 말고 복사해 둔다
docker volume create mazimi_pgdata16
docker run --rm -v mazimi_pgdata:/from:ro -v mazimi_pgdata16:/to alpine cp -a /from/. /to/
docker volume rm mazimi_pgdata
$C up -d db                               # 빈 17 볼륨
SKIP_PRE_RESTORE_BACKUP=true ./scripts/restore.sh backups/<적어 둔 파일>
```

바로 옮길 수 없으면 `.env.production`에 `LOCAL_POSTGRES_IMAGE=postgres:16-alpine`을 넣어 예전처럼 쓴다.

---

## 10. Supabase 마이그레이션 (선택)

로컬 PostgreSQL 대신 Supabase managed DB를 사용하려면:

1. [Supabase](https://supabase.com) 프로젝트 생성 (Seoul 리전 선택)

2. **Connect → Session pooler**에서 connection string 복사

3. `.env.production` 수정:
   ```
   DATABASE_MODE=external
   DATABASE_URL=postgres://postgres.[ref]:[password]@aws-0-ap-northeast-2.pooler.supabase.com:5432/postgres?sslmode=require
   SUPABASE_URL=https://[ref].supabase.co
   SUPABASE_SERVICE_ROLE_KEY=[service_role_key]
   ```

   API와 worker는 장시간 실행되는 SQLx 서비스이므로 prepared statement를
   지원하지 않는 transaction pooler(`6543`)를 사용하지 않는다.

4. `sudo ./scripts/deploy.sh` 실행. 스크립트는 로컬 PostgreSQL을 시작하지 않고
   `api-migrate`로 `infra/migrations`를 순서대로 적용한 뒤 API/worker를 기동한다.

5. Supabase SQL Editor/Table Editor에서 운영 스키마를 직접 수정하지 않는다.
   모든 스키마·기준 데이터 변경은 저장소의 마이그레이션 파일로 관리한다.

---

## 업데이트 배포 (코드 변경 후 재배포)

```bash
cd /opt/mazimi
git pull origin main
sudo make deploy
```

`make deploy`는 `./scripts/deploy.sh`를 호출하여 이미지 재빌드 + 롤링 재시작을 수행한다.

---

## 롤백

이전 커밋을 체크아웃해 `make deploy`를 다시 돌리면 안 된다. 되돌릴 배포가 마이그레이션을 추가했다면
이전 커밋의 `api-migrate`가 "previously applied but is missing in the resolved migrations"로 멈춘다.
데이터베이스는 그대로 두고 이전 이미지로 컨테이너만 바꾼다.

`deploy.sh`는 빌드 전에 api, worker, web마다 되돌릴 이미지를 정해 `rollback-<UTC 시각>` 태그를 붙인다.
정상으로 도는 이미지를 쓰고, 정상이 아니면 마지막으로 배포에 성공한 이미지(`last-good`)를 쓴다.
api나 web에 되돌릴 이미지가 없으면 빌드 전에 멈춘다. 그래도 배포해야 하면
`sudo DEPLOY_WITHOUT_ROLLBACK=true ./scripts/deploy.sh`를 쓴다. Caddy 설정이 잘못됐거나 지금 도는 사이트가 새 설정에
없어도 빌드 전에 멈춘다.

새 이미지는 마이그레이션이 끝날 때까지 `candidate` 태그로만 있다. 그전에 실패하거나 중단하면 돌던 버전은
그대로다. 그 뒤 새 버전이나 Caddy가 정상이 되지 않거나, Ctrl+C를 누르거나, 접속이 끊기면 이전 이미지를
스스로 되돌리고 실패로 끝난다. 접속이 끊긴 뒤의 기록은 `backups/deploy-rollback.log`에 남는다. 이미지만
되돌리고, 체크아웃한 코드, `compose.yml`, Caddyfile, 데이터베이스는 새 버전 그대로다.

**`deploy.sh`가 스스로 되돌리지 못하고 죽었으면(kill -9, 서버 재부팅) 먼저 `sudo ./scripts/deploy.sh`를 다시
실행한다.** 반쯤 바뀐 컨테이너를 치우고, Caddy와 손으로 연결한 네트워크까지 되살린다. 아래의 직접 되돌리기만으로는
부족하다. Docker가 죽은 배포의 중지 요청을 뒤늦게 끝내 방금 켠 서비스가 다시 멈출 수 있다.

배포가 성공한 뒤에 되돌려야 하면 직접 한다.

```bash
cd /opt/mazimi
C="docker compose --env-file .env.production -f compose.yml"
# deploy.sh가 planner/team 파일을 더했다면 여기에도 같은 -f 를 붙인다.
docker image ls mazimi-api                # rollback- 태그를 고른다
OLD=rollback-<UTC 시각>
for s in api worker web; do
  docker tag "mazimi-$s:$OLD" "mazimi-$s:latest"
  docker tag "mazimi-$s:$OLD" "mazimi-$s:last-good"
done
$C up -d --no-build --no-deps --force-recreate api worker web
```

체크아웃은 그대로 둔다. 이전 커밋의 `compose.yml`과 Caddyfile은 `infra/caddy/host/`를 읽지 않아, 체크아웃하면
같은 서버의 다른 사이트가 Caddy를 다시 만들 때 사라진다. 이전 이미지는 새 `compose.yml`에서도 돈다.

`ops-notify`가 없는 worker 이미지(이 프로그램이 처음 들어간 배포보다 앞선 버전)로 되돌리면 서버 알림의
메일과 운영 이벤트가 나가지 않는다. `OPS_ALERT_WEBHOOK_URL`이 있으면 웹훅만, `OPS_HOST_HEARTBEAT_URL`이
있으면 외부 감시만 남는다. 다시 새 버전을 배포할 때까지 `/api/ready`와 `docker compose ps`를 직접 본다.

`_sqlx_migrations`의 행을 지우거나 추가된 컬럼을 지우지 않는다. 정규화 버전을 올린 배포를 되돌릴 때는
이전 worker가 더 높은 버전의 행을 다시 정규화하지 않으므로, 해당 소스의 `source_snapshots.normalizer_version`을
0으로 낮춰야 다음 수집에서 이전 규칙으로 돌아간다.

---

## 문제 해결

| 증상 | 확인 명령 |
|------|----------|
| 서비스 시작 안 됨 | `make logs` |
| DB 연결 실패 | `docker compose exec db pg_isready -U wello` |
| SSL 발급 실패 | `docker compose logs caddy` — DNS 전파 확인 |
| API 500 에러 | `docker compose logs api` |
| 메모리 부족 | `docker stats` → 플랜 업그레이드 고려 |
