# 마지미 관리자와 공용 피그마

[관리자](https://mazimi-qa.tail874359.ts.net/)에서 [배너·퀵 팝업](https://mazimi-qa.tail874359.ts.net/admin/campaigns)을 저장하면 [Admin의 실시간 미리보기](https://www.figma.com/design/ZRSB1RNlOKD7arLZUOL9OU/Mazimi?node-id=346-1420)에 새 내용이 표시됩니다. 같은 항목은 바깥 프레임 주소를 유지합니다. 삭제하거나 게시 종료하면 자동으로 만든 내용이 사라집니다. 보존할 편집본은 따로 복사하세요. 피그마에서 편집한 내용은 제품으로 전송되지 않습니다.

앱 테스트에서는 관리자가 선택한 화면의 수정 전후 이미지가 재검사 성공 후에만 전달됩니다. 개인 PC의 수정 도구가 검사 이미지 전송을 마치면 서버가 반영합니다. 홈페이지와 피그마의 연결에는 개인 PC나 데스크톱 플러그인이 필요 없습니다.

## 관리자 로그인

- [팀 주소](https://mazimi-qa.tail874359.ts.net/)에 아이디와 비밀번호를 입력합니다. 주소 뒤에 기존 초대 코드가 있는 링크는 팀 테스트 전용입니다.
- 기존 관리자의 최초 등록과 재설정은 **계정 설정**에서 시작합니다. 기존 계정 확인을 마치면 10분 안에 한 번 쓸 수 있는 설정 권한을 발급합니다. 새 비밀번호는 Argon2id 해시로 저장합니다. 권한이 없는 회원에게 관리자 권한이 생기지 않습니다.
- 사용자 권한, 비밀번호, 등록 권한은 마지미 API에서 확인합니다. 팀 테스트 서버에는 비밀번호나 마지미 API 토큰이 전달되지 않습니다. 비밀번호를 다섯 번 잘못 입력하면 해당 계정의 비밀번호 로그인은 5분간 잠깁니다.

## 서버 구성

이미 운영 중인 서비스는 기존 볼륨과 기기 등록을 유지합니다. [팀 테스트 배포](../../team-qa/deploy.md)에 나오는 전용 네트워크, 이력 및 서버 키를 준비한 호스트에서 다음 절차를 사용합니다.

1. 배포한 API 이미지의 `api-migrate`로 `20261220000004_admin_credentials.sql`까지 적용합니다. API와 웹의 환경에 `MAZIMI_TEAM_SITE=https://mazimi-qa.tail874359.ts.net`을 설정합니다. `scripts/deploy.sh`는 이 주소에서 `infra/docker/compose.team.yml`을 추가합니다.
2. 아래 명령으로 서버 내부용 키와 웹 전용 초대 정보를 준비합니다. `QA_REVISION`은 [팀 검사 이미지](../../team-qa/deploy.md)의 태그입니다. 초대 키를 교체하면 이 단계를 다시 실행합니다. 비밀값은 출력하지 않습니다.

```sh
docker volume create mazimi-admin-web
docker volume create mazimi-admin-bridge
docker run --rm --read-only --network none --user root \
  -v mazimi-qa-access:/run/keys:ro \
  -v mazimi-admin-bridge:/out/board -v mazimi-admin-web:/out/web \
  --entrypoint node "mazimi-team-qa:$QA_REVISION" funnel/provision.mjs
```

3. 팀 검사 컨테이너에 `-v mazimi-admin-bridge:/run/mazimi-team:ro` 및 `-e QA_BRIDGE_FILE=/run/mazimi-team/bridge`를 추가합니다. `QA_FUNNEL_ORIGIN`은 위의 팀 주소와 동일합니다. 웹을 팀 오버레이와 함께 배포한 뒤 `tools/team-qa/funnel/Caddyfile`을 반영합니다. 외부에서 `/internal/figma/next`는 404이고, 인증 없이 `/bff/team/api/state`에 접근할 수 없어야 합니다.
4. 공용 피그마 권한은 서버의 `mazimi-figma-auth` 볼륨에만 보관합니다. 새 서버에서 이 볼륨을 만들 때는 컨테이너 사용자 1000이 쓸 수 있게 하고 `codex mcp login figma`로 파일 편집 권한을 가진 운영자 한 명이 동의합니다. 원격 SSH로 승인할 때는 콜백을 `127.0.0.1:18472`에만 전달합니다. 팀원이 개별 피그마 연결 코드를 만들 필요가 없습니다. 권한이 만료되면 전송 서비스를 멈추고 같은 볼륨에서 다시 승인합니다.
5. 이 폴더에서 다음 명령으로 배포합니다. `DESIGN_VERSION`을 바꿔 새 버전을 배포할 수 있습니다. 장애가 발생하면 이전 태그와 같은 볼륨을 사용합니다.

```sh
node --test sync.test.mjs
docker compose config --quiet
docker compose build sync
docker compose up --wait -d --no-build
docker compose logs --tail 10 sync
```

## 운영 확인

- 서버의 인증된 Figma MCP 연결은 고정된 관리자 페이지와 미리보기 섹션에서만 작업합니다. 등록된 CLI는 MCP 통신만 처리합니다. 모델 호출과 사용자 입력을 실행하는 기능은 없습니다.
- 대기 중에는 3초마다 내부 대기열만 확인합니다. 관리자 화면에서 **피그마 연결됨**을 확인합니다. **피그마 대기 중**이 계속되면 서비스 상태, 파일 쓰기 권한과 볼륨을 확인합니다.
- 전송하는 설문 데이터는 제목, 버튼 문구, 질문, 선택지, 다음 질문 연결, 공용 이미지와 표시 상태입니다. 응답, 사용자 정보, 대상 조건, 내부 관리 이름은 보내지 않습니다. 이미지 업로드는 대상 노드와 일치하는 피그마 일회용 주소만 허용합니다.
- 기록 볼륨에는 아직 보내지 못한 항목이 남습니다. 확인을 받은 뒤 전송 파일을 지웁니다. `/data/placements.json`에는 재시도 및 위치 파악에 필요한 ID와 진행 상태만 있습니다. 같은 볼륨에 전송 서비스 한 개만 실행합니다.
- 로그에는 인증 정보, 일회용 URL, 입력 문구와 검사 이미지를 남기지 않습니다. `/data` 공유, 공개 포트 추가, 개인 AI 계정의 인증 파일 복사를 피하세요.
