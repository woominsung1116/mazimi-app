# 마지미 팀 테스트 독립 배포

이 절차는 테스트 서비스만 다룹니다. 앱 API, 운영 DB와 분리된 내부 Docker 네트워크에서 브라우저 하나를 실행합니다. [로컬 준비](README.md#로컬-실행)를 마친 뒤 `tools/team-qa`에서 명령을 실행합니다. 아래 예시는 새로 만드는 서버용입니다.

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
  -e QA_ORIGIN="$QA_ORIGIN" mazimi-team-qa:"$QA_REVISION"
docker exec mazimi-team-qa node health.mjs
docker network connect mazimi-qa-private mazimi-caddy-1
```

키를 보관하는 위치와 팀 초대 파일을 구분합니다. 서버 키 파일은 공유하지 않습니다. 초대는 URL 조각으로 전달하고 세션이 만들어지면 주소창에서 지웁니다. 세션 쿠키는 7일 동안 유효합니다. 팀에서 공유한 초대 자체는 서버 키를 교체할 때까지 유효합니다.

## 프록시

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
- 초대 링크가 노출되거나 구성원이 바뀌면 새로운 키와 별도의 키 볼륨을 준비합니다. 기존 기록 볼륨은 유지한 채 새 키로 컨테이너를 교체합니다. 이전 링크와 쿠키, 로컬 도구의 기존 연결 정보가 거부되는지 확인한 뒤 팀에 새 링크를 전달합니다.
- 수정 도구는 운영 서버에서 실행하지 않습니다. 개인 PC의 `npm run edit`이 현재 로그인한 사용자 권한을 사용합니다. GitHub 검토 요청은 초안 단계로만 생성합니다.
