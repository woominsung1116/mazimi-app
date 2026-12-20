# 마지미 팀 테스트 독립 배포

이 절차는 테스트 서비스만 다룹니다. 내부 Docker 네트워크에서 브라우저 하나를 실행합니다. 앱 검색은 배포 이미지의 `QA_INTERNAL_CADDY=1`로 내부 Caddy를 통해 앱의 공개 API를 읽습니다. 게스트 로그인 방식 조회와 공개 혜택 목록 GET만 허용하며 HTTPS 인증서를 확인합니다. 사용자 세션이나 운영 DB 자격 증명은 사용하지 않습니다. 연결에 실패하면 검사 실패로 표시됩니다. [로컬 준비](README.md#로컬-실행)를 마친 뒤 `tools/team-qa`에서 명령을 실행합니다. 아래 예시는 새로 만드는 서버용입니다.

## 서버 이미지 준비

```sh
node stage.mjs .bundle
docker build --build-arg REVISION="$QA_REVISION" -t mazimi-team-qa:"$QA_REVISION" .bundle
```

새 버전에는 다른 빈 출력 경로와 태그를 사용합니다. `stage.mjs`는 루프백 API용 Expo 번들인지 확인하고 허용한 서버 파일과 고정한 판독기, 라이선스만 복사합니다. 로컬 수정 도구, 인증 파일과 실행 기록은 포함하지 않습니다. 다른 아키텍처의 호스트로 옮길 때는 해당 플랫폼으로 빌드하고 양쪽의 이미지 ID를 대조하세요.

## 최초 실행

`QA_ORIGIN`에는 경로와 끝 슬래시를 제외한 전용 HTTPS 원점을 설정합니다. 개인 CLI 연결은 배포한 팀 호스트와 로컬 테스트 주소만 허용합니다. 도메인을 옮기면 `mcp.mjs`의 허용 주소도 같이 확인하세요.

```sh
export QA_ORIGIN=https://qa-mazimi.168.138.36.235.sslip.io
umask 077
mkdir -p .state
node --input-type=module -e '
  import {accessFor,randomSecret} from "./access.mjs";
  import {writeFileSync} from "node:fs";
  const key=randomSecret();
  const opts={flag:"wx",mode:0o600};
  writeFileSync(".state/server-key",key,opts);
  writeFileSync(".state/team-link.txt",accessFor(key,process.env.QA_ORIGIN).link+"\n",opts);
'
docker network create --internal mazimi-qa-private
docker volume create mazimi-qa-access
docker volume create mazimi-qa-history
docker run --rm -i --network none --read-only --user root \
  -v mazimi-qa-access:/private --entrypoint sh mazimi-team-qa:"$QA_REVISION" \
  -c 'set -euC; umask 077; cat > /private/entry; chown node:node /private/entry' < .state/server-key
docker run -d --name mazimi-team-qa --network mazimi-qa-private --restart unless-stopped \
  --init --user node --read-only --tmpfs /tmp:rw,nosuid,nodev,size=360m,mode=1777 \
  --shm-size=224m --cpus=1.5 --memory=1100m --pids-limit=225 \
  --cap-drop ALL --security-opt no-new-privileges=true \
  --log-driver json-file --log-opt max-size=5m --log-opt max-file=2 \
  -v mazimi-qa-access:/run/keys:ro -v mazimi-qa-history:/data \
  -e QA_ORIGIN="$QA_ORIGIN" -e QA_FUNNEL_ORIGIN="${QA_FUNNEL_ORIGIN:-}" \
  mazimi-team-qa:"$QA_REVISION"
docker exec mazimi-team-qa node health.mjs
docker network connect mazimi-qa-private mazimi-caddy-1
```

키를 보관하는 위치와 팀 초대 파일을 구분합니다. 서버 키 파일은 공유하지 않습니다. 초대는 URL 조각으로 전달하고 세션이 만들어지면 주소창에서 지웁니다. 세션 쿠키는 7일 동안 유효합니다. 팀에서 공유한 초대 자체는 서버 키를 교체할 때까지 유효합니다.

## Tailscale 팀 링크

[Tailscale Funnel](https://tailscale.com/docs/features/tailscale-funnel)은 팀원이 일반 브라우저로 들어오는 인터넷 주소입니다. 주소와 팀 초대는 구분합니다. 통합 서버에서 초대 없이 사이트를 열면 관리자 아이디와 비밀번호를 입력하는 화면이 나옵니다. 인증 전에는 검사 기록과 이미지를 볼 수 없습니다. 관리자 로그인과 공용 피그마 연결은 [통합 설정](../figma-sync/server/README.md)을 적용합니다.

전용 노드는 [별도 Compose 구성](funnel/compose.yaml)으로 실행합니다. 기본 운영망이나 호스트 파일 시스템을 연결하지 않습니다. Tailscale은 사용자 공간에서 실행하고 프록시는 같은 컨테이너 네트워크의 루프백만 사용합니다. 별도 상태 볼륨을 보존합니다.

1. 위의 내부 네트워크와 팀 서비스를 준비합니다. 아래 명령은 `tools/team-qa/funnel`에서 실행합니다. 최초 한 번 서비스 운영자가 기기를 연결합니다.

```sh
chmod 644 Caddyfile
docker compose up -d --wait
docker compose exec tail tailscale up --hostname=mazimi-qa --accept-dns=false --accept-routes=false --ssh=false
docker compose exec tail tailscale status
```

2. 실제 기기 주소를 확인한 후 위의 팀 컨테이너 실행 환경에 `QA_FUNNEL_ORIGIN=https://mazimi-qa.tail874359.ts.net`을 지정합니다. 주소가 달라지면 `access.mjs`의 허용 목록과 테스트도 갱신합니다. 로그인 코드와 세션 쿠키는 주소별로 분리하며 검사 기록만 공유합니다.
3. 같은 네트워크에서 서비스 상태를 확인한 뒤 HTTPS 경로를 엽니다. 서비스가 재생성돼도 이 명령은 기존 인증과 설정이 유지되면 다시 실행할 필요가 없습니다.

```sh
docker compose exec -T tail wget -qO- --header='Host: mazimi-qa.tail874359.ts.net' http://127.0.0.1:8792/healthz
docker compose exec tail tailscale funnel --bg --https=443 http://127.0.0.1:8792
docker compose exec tail tailscale funnel status
```

4. 최초 초대는 서버 측 `accessFor`에 전용 원점을 지정해 생성하고 운영자만 읽을 수 있는 파일로 직접 받습니다. 서버 키와 초대 링크, 기기 승인 주소를 저장소와 배포 로그에 남기지 않습니다. 초대로 들어간 팀원은 **링크 복사**를 눌러 전달합니다. 기기 키 만료일과 접속 상태는 Tailscale 관리 화면에서 확인합니다.

팀 링크의 외부 제공만 중지할 때는 `docker compose exec tail tailscale funnel --https=443 off`를 실행합니다. 초대가 유출됐다면 아래 키 교체 절차도 진행합니다.

## 기존 주소의 프록시

팀 서비스에 호스트 포트를 열지 않습니다. 기존 Caddy 설정을 백업한 뒤 해당 파일에 아래 호스트만 추가합니다. 기존 사이트를 유지하고 `caddy validate`로 후보 파일을 검사한 후 `caddy reload`로 반영합니다.

```caddyfile
qa-mazimi.168.138.36.235.sslip.io {
	request_body {
		max_size 2KiB
	}
	reverse_proxy mazimi-team-qa:8790 {
		header_up X-Real-IP {remote_host}
	}
}
```

- `/healthz`는 200, 초대 없는 `/api/state` 및 개별 결과 이미지 요청은 401이어야 합니다. 프록시에서 방문자 주소 헤더를 덮어씁니다. 요청 본문이나 인증 헤더는 기록하지 않습니다.
- Caddy 컨테이너를 **재생성**하면 `docker network connect mazimi-qa-private mazimi-caddy-1`로 다시 연결합니다. 로컬 운영 구성에서 [선택 오버레이](../../infra/docker/compose.team-qa.yml)를 기본 Compose 파일에 함께 적용하면 재생성할 때도 두 네트워크에 연결됩니다.
- 팀 서버만 업데이트할 때 진행 중인 요청이 끝났는지 먼저 확인합니다. 기존 컨테이너를 멈추고 이름을 변경해 보관한 뒤 같은 볼륨·이름으로 새 이미지를 실행합니다. 문제 발생 시 이전 태그와 동일한 볼륨으로 되돌립니다. 두 서버가 같은 이력 볼륨에 동시에 쓰면 안 됩니다.
- 초대 링크가 노출되거나 구성원이 바뀌면 새로운 키와 별도의 키 볼륨을 준비합니다. 기존 기록 볼륨은 유지한 채 새 키로 컨테이너를 교체합니다. 통합 서버에서는 새 키 볼륨으로 `funnel/provision.mjs`를 다시 실행해 관리자 웹에 쓰는 초대 정보도 갱신합니다. 이전 링크와 쿠키, 로컬 도구의 기존 연결 정보가 거부되는지 확인한 뒤 팀에 새 링크를 전달합니다.
- 수정 도구는 운영 서버에서 실행하지 않습니다. 개인 PC의 `npm run edit`이 현재 로그인한 사용자 권한을 사용합니다. GitHub 검토 요청은 초안 단계로만 생성합니다.
