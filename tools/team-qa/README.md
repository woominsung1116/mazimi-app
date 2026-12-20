# 마지미 팀 테스트

## 검사하기

1. 팀에서 받은 초대 링크 전체를 브라우저에서 엽니다. 이를 가진 사람은 기록을 보고 검사를 요청할 수 있습니다. 링크는 팀 안에서만 전달합니다.
2. ‘부산 금정구 혜택만 잘 뜨는지 봐 줘’, ‘검색 중에 필터가 숨겨지는지 확인해 줘’처럼 적거나 항목을 누릅니다.
3. 진행 중인 화면을 같이 보고, 화면을 눌러 크게 볼 수 있습니다. 좌우 버튼은 단계를 바꾸고 위쪽 목록은 이전 기록을 엽니다. 요청한 브라우저에서만 중지할 수 있습니다.
4. 실패했다면 **실패한 항목만 다시**를 누릅니다. 홈을 열지 못해 보류했던 검사는 홈과 함께 다시 확인합니다.

한국어 요청은 등록된 시나리오를 고릅니다. 기본 검사는 AI 사용량이 들지 않고 팀 서버가 실행하므로 개인 PC를 닫아도 계속됩니다. 실제 모바일 웹 코드에 예시 계정과 가상 공고를 연결합니다. 화면은 단계별 캡처입니다. 운영 계정과 실제 제출, 알림 수신, 네이티브 로그인은 [기기에서 따로 확인합니다](../../docs/mazimi-team-guide.md).

## 테스트한 화면 수정하기

PC에서 한 번 준비한 후, 같은 브라우저로 사용합니다. Git과 Node.js 22.14 이상, 실행 중인 Docker, [GitHub CLI](https://cli.github.com/)가 필요합니다. 변경을 올리려면 마지미 저장소의 쓰기 권한이 필요합니다.

```sh
git clone https://github.com/woominsung1116/mazimi-app.git
cd mazimi-app/tools/team-qa
gh auth login
npm run edit
```

이미 받은 저장소와 로그인한 계정은 그대로 사용할 수 있습니다. 처음 실행하면 초대 링크를 터미널에 붙여 넣습니다. 연결 창이 열리면 이 컴퓨터에서 팀 화면을 수정할 수 있습니다. 다음에 PC를 다시 켜면 같은 폴더에서 `npm run edit`만 실행합니다.

1. 팀 테스트 결과에서 바꿀 단계를 고르고 **이 화면 수정**을 누릅니다. 요청을 적고 **내 PC에서 계속**을 선택합니다.
2. 간단한 문구는 **직접 수정**을 고르고 화면에 보이는 문구와 새 문구를 입력합니다. 문구가 여러 곳에 있으면 주변 단어를 포함합니다. 화면에 표시한 공고의 원본 데이터는 변경할 수 없습니다.
3. 자연어로 바꾸려면 로그인한 개인 Codex 또는 Claude Code를 고릅니다. **수정안 만들기**를 누를 때 선택한 CLI를 한 번 호출합니다. 요청과 관련 코드 발췌가 해당 제공자에게 전송됩니다. 사용량과 결제 방식은 각자 로그인한 CLI의 계정·설정에 따릅니다. 비밀키나 개인정보를 적지 마세요.
4. 변경될 부분을 검토하고 **다시 검사하고 비교하기**를 누릅니다. 첫 실행은 앱을 빌드하는 데 몇 분 걸릴 수 있습니다. 양쪽 화면을 각각 눌러 확대할 수 있습니다.
5. 검사에 통과하면 **GitHub에 검토 요청**을 선택할 수 있습니다. 확인창에서 동의하면 개인 GitHub 계정으로 새 브랜치와 초안 PR을 만듭니다. 현재 저장소는 공개이므로 변경된 코드도 공개됩니다. 입력한 요청, 검사 화면과 초대 링크는 본문에 첨부하지 않습니다. 병합과 앱 배포는 별도로 진행합니다.

수정은 컴퓨터별로 연결된 로컬 브라우저에서 진행합니다. 팀 초대만으로 다른 사람의 CLI에 명령을 보낼 수 없습니다. 연결 창은 PC에서만 열립니다. 휴대폰에서 검사를 시작했다면 PC로 같은 기록을 다시 여세요.

### 수정 과정과 제한

- 팀 서버에서 개인 PC로 검사 번호, 항목, 단계 및 직접 적은 문구만 주소의 `#` 뒤에 전달합니다. 개인 PC가 팀 서버에서 해당 단계의 예시 이미지를 읽습니다. 입력한 문구는 열어 본 다음 확인해야 실행됩니다.
- 로컬 서버는 `127.0.0.1:8791`에만 열립니다. 임시 연결 파일 `.state/editor-start.html`을 공유하지 마세요. `Ctrl+C`로 종료하면 해당 실행의 연결 권한도 끝납니다.
- GitHub의 최신 `main`에서 [화면별로 정한 파일](editor/scope.mjs)을 읽습니다. 화면 문구·스타일·배치 범위에서 바꾸며 원본 문자열 한 곳과 정확히 일치하는 작은 변경만 받습니다. 로컬 작업 디렉터리나 브랜치를 변경하지 않습니다.
- 별도 Docker 이미지에서 타입 검사, Expo 웹 빌드, 같은 화면 크기의 관련 검사를 수행합니다. 첫 준비 시 공개 빌드 의존성과 고정한 테스트 도구를 내려받습니다. 수정 코드를 실행할 컨테이너는 네트워크와 호스트 마운트 없이 실행합니다. 검사가 실패하거나 기준 커밋이 바뀌면 다시 검토해야 합니다.
- [Codex 비대화형 사용](https://developers.openai.com/codex/noninteractive/)과 [Claude Code CLI](https://code.claude.com/docs/en/cli-reference)는 PC에 설치한 프로그램을 사용합니다. 제공자 로그인 정보는 팀 서버에서 저장하지 않습니다. 기존 CLI가 없다면 직접 수정으로 시작할 수 있습니다.

## 개인 AI에게 검사 부탁하기

브라우저 검사와 화면 수정에 이 설정은 필요하지 않습니다. 개인 AI 대화에서 검사를 시작할 때만 연결합니다. `tools/team-qa`에서 아래 명령으로 개인 초대를 등록합니다.

```sh
node mcp.mjs --connect
```

사용 중인 도구 하나만 선택합니다.

```sh
node mcp.mjs --install codex
node mcp.mjs --install claude
```

새 대화에서 ‘마지미 설문을 테스트해 줘’라고 요청하세요. MCP 도구는 검사 목록, 검사 시작, 결과 요약, 실패 재검사 네 개입니다. 이 연결로 코드를 쓰거나 GitHub에 올릴 수 없습니다. [Codex MCP](https://developers.openai.com/codex/mcp/)와 [Claude Code MCP](https://code.claude.com/docs/en/mcp)를 참고하세요.

`~/.config/mazimi-team-qa/client.json`은 개인 연결 파일입니다. 링크를 바꿨다면 다시 등록합니다. 연결 해제는 `codex mcp remove mazimi` 또는 `claude mcp remove --scope user mazimi`로 진행하고 본인 PC의 개인 연결 파일도 정리합니다.

## 개발과 운영

### 검사 역할

[검사 목록](catalog.mjs)이 항목별 담당과 예상 순서를 정합니다. 진행 담당은 요청을 검사 ID로 변환하고 중복과 순환을 검사합니다. 홈이 열리는지 먼저 확인한 다음, 개별 담당이 매번 새 브라우저 컨텍스트로 자기 항목만 실행합니다.

| 담당 | 확인 사항 |
| --- | --- |
| 시작·검색 | 홈, 검색 중 필터, 연관 혜택 |
| 지역 | 부산 금정구와 부산 전역을 포함하고 다른 구 전용 혜택은 제외 |
| 혜택·브랜드 | 조건별 대안, 미충족 항목 제외, 즐겨찾기 추가·해제 |
| 비회원 | 로그인 필요 기능의 접근 제한 |
| 설문 | 한 문항, 분기와 관심 설문, 중복 응답 방지 |
| 비서 | 추가 질문과 목적 선택 1회 전달 |
| 결과 확인 | 단계 수, 화면 캡처, 접근성 트리와 실행 기록 일치 |

동시에 브라우저 하나만 실행합니다. 팀 전체에서 진행·대기 합계 4건, 요청자당 동시에 1건까지 받습니다. 완료 이력은 최근 10건만 보관합니다. 서버 재시작 시 미완료 상태는 중지로 복원합니다. 같은 소스와 너비에서 성공한 홈 검사는 재사용합니다. [mobile-agent-testers](https://github.com/pierridotite/mobile-agent-testers/tree/ad04f686d8f77e7829456315e48384cc8690d796)의 결과 판독기와 추적 검사를 [고정 버전으로 검증](audit.py)합니다.

### 로컬 실행

저장소 루트에서 실행합니다. Python 3, Node.js 22.14 이상과 npm, Git이 필요합니다. Expo 내보내기는 기존 번들과 섞이지 않게 새 출력 디렉터리를 사용합니다.

```sh
git clone https://github.com/pierridotite/mobile-agent-testers.git ../mobile-agent-testers
git -C ../mobile-agent-testers checkout --detach ad04f686d8f77e7829456315e48384cc8690d796
export MAT_ROOT="$(cd ../mobile-agent-testers && pwd)"
export QA_WEB="$(pwd)/releases/mobile-figma"
export QA_REVISION="$(git rev-parse --short HEAD)"
(cd apps/mobile && npm ci && EXPO_NO_DOTENV=1 EXPO_PUBLIC_API_URL=http://127.0.0.1:8080 npx expo export --platform web --output-dir "$QA_WEB")
cd tools/team-qa
npm ci
npx playwright install chromium
npm test
npm run check
npm start
```

초대 링크는 `.state/team-link.txt`에 기록합니다. 다른 터미널에서 `node tests/check-board.mjs`로 두 브라우저의 동시 열람, 진행 표시, 권한, 기록, 확대와 화면 폭을 확인합니다. `QA_WIDTH=320 npm run check -- search local`처럼 일부 항목만 실행해도 됩니다. 화면 폭은 320, 390, 430입니다.

### 서버

[배포 예시](deploy.md)에 별도 서비스 구성과 백업, 키 교체 방법이 있습니다. 팀 서버에는 GitHub 로그인이나 개인 AI CLI를 설치하지 않습니다.
