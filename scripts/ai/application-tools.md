# 비서의 신청 방식 선택과 검증

비서는 선택된 혜택 ID로 신청 준비 정보를 조회한다. 신청 방식은 API의 `application_preparation::form_route`가 현재 회차, 사용자가 저장한 접수 방식, 검증된 양식, 접수처 근거로 결정한다. 같은 값이 `get_preparation`과 `open_form_fill`에도 담긴다. 비서 모델은 기관 URL이나 제출 권한을 만들 수 없다.

| form_route | 기기에서 할 일 |
|---|---|
| file | 공식 파일 작성 요청을 보낸다. 초안은 승인 카드로 연다. |
| web | 기관 주소를 안내한다. 사용자가 선택하면 최신 정보를 조회하고 같은 접수처일 때만 연다. |
| choice | 사용자가 파일 또는 웹을 고른다. 두 도구 중 하나만 실행한다. |
| guided | 도우미에서 필요한 항목을 복사할 수 있다. |
| review | 접수 방식, 공고 변경, 허용된 주소를 다시 확인한다. |
| unavailable | 모집 기간과 신청 필요 여부를 확인한다. 신청서 작성을 시작하지 않는다. |

## 파일

작성 요청 뒤 유효한 공개 양식이 한 개인 경우에만 미리 받는다. PDF는 검증된 기관 원본, HWP와 HWPX는 원본 해시와 연결된 변환 PDF를 쓴다. 기기 메모리에는 최대 2분 동안 한 파일만 두며 사용자 입력값을 저장하지 않는다. 도우미에서 최신 자료와 파일 크기, SHA-256을 대조한다. 내장 입력란이나 검수한 좌표가 없는 문서는 복사 안내로 전환한다. 후보 파일과 공고문은 검증된 양식으로 사용할 수 없다.

복지로 후보 파일은 API에 등록된 같은 모집 회차에 한해 서류를 찾을 때 쓸 이름만 최대 세 개 표시한다. 이름에 연도 불일치, 보조 서식, 예시, URL 표시가 있는 경우 제외한다. 후보의 URL과 내용은 앱에 주지 않는다. 보관 중인 파일을 직접 쓰려면 ‘내려받은 PDF로 작성해줘’를 선택한다. PDF는 암호 없이 8 MB 이하, 최대 10쪽이다. 기기에서 PDF의 내장 입력란을 찾아 제안하고 평면 문서도 사용자가 칸을 놓을 수 있다. 지원되지 않는 한글 문서는 사용자가 먼저 PDF로 저장한다. 내보낼 때 원본의 첨부나 스크립트가 들어가지 않도록 페이지를 이미지로 다시 만들며 인쇄 품질과 제출 허용 여부를 직접 확인해야 한다. 이 경로는 공식 검증 양식을 등록하지 않는다.

## 웹

공식 접수처 링크는 신청서가 존재한다는 보장이 없다. 기기에서 호스트, 선택한 접수 경로, 사용자 선택 이후의 공고와 URL 변경을 검사한다. 로그인은 사용자가 기관에서 직접 진행한다. 같은 웹뷰에서 로그인 후 신청 화면으로 이동할 때 최신 공고와 정확한 주소를 다시 대조한다. 새 창이나 다른 출처의 인증이 필요하면 기본 브라우저에서 처음부터 진행한다. 자동으로 인증 요청을 보내거나 로그인 결과를 추측하지 않는다.

공식 안내의 ‘신청 방법 찾기’, ‘서류 항목 찾기’는 사용자가 누를 때 해당 공고의 제목 위치로만 이동한다. 정부24의 끝 슬래시 외에는 주소가 바뀌면 정지한다. 항목을 찾아도 첨부가 없을 수 있다. 앱은 페이지에서 주소나 입력값을 받지 않는다.

신청 화면의 작성 도우미에서 필요한 항목을 복사할 수 있다. 검증한 네 주소에서는 직접 선택한 한 칸에 값을 넣을 수도 있다. 송신할 값과 도메인을 확인하고 사용자가 ‘이 값만 입력’을 누르면 계획을 다시 읽는다. 최상위 주소, 현재 포커스, 본인용 라벨, 빈 값, 같은 출처의 POST 폼 등 모든 조건이 일치할 때만 해당 칸을 채운다. 입력 이벤트는 기관에서 바로 처리할 수 있다. 기관이 읽기 전용으로 설정한 칸, 로그인, 인증번호, 결제, 동의, 서명, 제출 버튼은 조작하지 않는다. 로그인 경로나 폼 구조가 달라진 경우 사용자가 직접 작성한다.

제출 전 확인에서는 공고, 입력 내용과 첨부를 사용자가 대조한다. 최신 신청 경로를 한 번 더 확인한 다음 기관의 제출 버튼은 사용자가 직접 누른다. 접수증 단축키는 같은 사용자의 같은 혜택에 한해 60초 동안 제목만 넘긴다. 기관이 발급한 파일이나 사진을 고르면 보관함에서 기기에 암호화한다. 신청 상태를 변경하지 않는다.

운영 정책은 모든 기관에서 `can_autofill=false`와 `can_submit=false`를 유지한다. 이 두 값은 비서가 기관에 초안을 만들거나 제출할 권한이다. 사람이 직접 누르는 개별 입력 기능은 에이전트 도구로 호출할 수 없다. LH의 [청년전세임대 안내](https://apply.lh.or.kr/lhapply/cm/cntnts/cntntsView.do?cntntsId=1138&mi=1171)와 [청약 연습](https://apply.lh.or.kr/lhapply/cm/cntnts/cntntsView.do?cntntsId=1237&mi=1309)은 절차를 파악하는 데 썼다. [자동 접근 제한](https://apply.lh.or.kr/robots.txt)이 있는 로그인이나 파일 경로는 수집하지 않는다.

## 대행 연동 모의 시험

`lib/formFill/webSession.ts`는 기관이 인증 요청, 접수 내역 사전 검토, 동일 요청 중복 방지, 접수증 대조를 지원하는 경우를 위한 인터페이스다. 운영 앱에서는 이 인터페이스를 구현한 기관이 없다. 테스트는 브라우저의 모든 네트워크 요청을 가로채고 가상 기관 주소의 한 페이지에서만 진행한다. 기관 코드에서 선언한 항목만 허용한다. 주거, 학기, 응시일, 행사의 서로 다른 항목을 시험한다. 기기 화면에 보인 값과 제출 직전 값이 다르면 중단한다. 기관이 돌려준 접수증의 시도 ID, 사용자 세션, 사업, 회차와 버전도 대조한다. 접수 응답을 잃으면 같은 시도에 대한 접수증만 조회한다. 운영 연동에는 실제 기관의 지원, 승인된 접수 범위, 만료와 계정 연결, 앱 재시작에도 유지되는 기관 측 중복 방지와 결과 조회가 필요하다.

```sh
cargo test -p api --test api_tests -- link_resolver_cases agent_cases::apply_journey
cd apps/mobile
node scripts/check-agent-forms.cjs
MAZIMI_TEST_CHROME=/path/to/chromium node scripts/check-application-web.cjs
```

브라우저 시험에는 Playwright가 필요하다. `MAZIMI_MOCK_OUTPUT`을 지정하면 지정한 로컬 폴더에 가상 기관의 인증 대기, 제출 전 검토, 접수증 화면을 기록한다.

## 전체 혜택의 신청 지원 점검

공개 중인 전체 목록은 금융성 항목까지 포함한다. 추천용 위키는 금융성 항목을 제외하므로 분모가 다를 수 있다.

1. 읽기 전용 연결로 `scripts/ai/application_inventory.sql`과 `scripts/ai/application_files.sql`을 같은 스냅샷에서 실행한다. psql의 `-X -qAt`로 각 결과를 JSONL로 저장한다. 입력에는 기관 자료와 링크가 있어 외부 배포하지 않는다.
2. 아래 명령으로 해당 연도에 맞춰 점검한다. 원본 링크는 방문하지 않는다. 두 자료의 후보 수가 달라지면 새 스냅샷으로 다시 실행한다.

```sh
cargo run --quiet -p api --example application_inventory < input.jsonl > routes.jsonl
python3 scripts/ai/application_summary.py routes.jsonl files.jsonl 2026
```

- `record`는 정부24·복지로·온통청년의 서비스 식별자, 경로와 선택된 안내 주소의 일치 여부다. 경로 일치만으로는 현재 페이지가 열리는지, 신청 가능한지 알 수 없다. 앱은 안내를 열기 직전에 다시 확인한다. 로그인, 신청 상태 기록, 폼 자동 입력을 호출하지 않는다.
- `mode`는 사용자 선택 전의 안내 유형이다. `hints`는 공고의 상세 신청 방법에만 있는 단서이며 채널을 추가하거나 온라인 접수 권한을 부여하지 않는다. 저장된 접수 방식은 기기에서 최신 준비 정보를 읽은 후 반영한다. 실제 신청 경로는 항상 사용자별 신청 준비 API를 따른다.
- `review_live`가 참이면 검증 자원이 존재하므로 해당 혜택의 신청 준비 API에서 현재 자원의 만료, 회차, 승인 상태를 따로 대조한다. 일괄 점검은 선택된 원본 안내 주소를 기준으로 하며 실시간 보정으로 바뀐 주소를 직접 열지 않는다.
- 파일명 분류는 검토 우선순위를 정한다. 이름에 신청서가 포함되어도 사업·회차·대상 확인과 다운로드 권한 및 파일 해시 검증을 거쳐야 한다. 부속 서류를 본 신청서로 자동 등록하지 않는다.

## 운영 점검

- 운영 워커의 신청 경로 판독 작업은 매시 32분에 실행한다. APPLY_LINKS_ENABLED=true, APPLY_LINKS_MAX_PROGRAMMES=150, APPLY_LINKS_CONFIRM_AFTER_MINUTES=60 설정으로 첫 검증 뒤 최소 한 시간 후 다시 같은 신청 단계를 찾은 경로만 게시한다. 접근 거절과 일시 오류는 재시도 대상으로 남긴다. 기존 수동 검토 결과는 보존한다.
- systemd의 mazimi-application-watch.timer가 매일 한국 시간 06시 05분부터 2분 이내에 실행된다. 수동 최초 실행 및 재점검은 sudo systemctl start mazimi-application-watch.service 로 한다. 서버 운영자만 볼 수 있는 /var/lib/mazimi-application-watch 에 latest.json과 최근 35회 changes 파일을 남긴다. 통계는 journalctl -u mazimi-application-watch.service 로 확인한다.
- 각 점검은 공개 중인 혜택, 선택된 주소 및 응답 내용의 식별값, 신청 경로 판독 결과, 양식 이름·해시·승인 범위·만료를 한 번에 읽는다. 주소 원문, 입력값, 계정 및 보관함은 저장하지 않는다. 최초 실행은 비교 기준이다. 빈 결과, 중복, 고아 자료 또는 20% 초과 감소 시 이전 기준을 유지하고 실패한다. 기관 응답 본문이 동적으로 바뀔 수 있으므로 변화 자체로는 공고를 내리지 않는다. 검증 경로 밖인 파일은 다운로드하지 않는다.
- 되돌릴 때는 타이머를 sudo systemctl disable --now mazimi-application-watch.timer 로 중지한다. 신청 경로 재검사는 APPLY_LINKS_ENABLED=false 로 바꾸고 worker만 다시 만든다. 기존 권한, 등록 상태 및 검토 이력은 그대로 둔다.

## 비서 실행 평가

`scripts/ai/check-application-outcomes.sh`는 격리된 로컬 환경에서 수동으로 실행한다. 테스트용 PostgreSQL의 주소를 `TEST_DATABASE_URL`에 넣고, 데이터베이스 이름은 `journey`로 끝나게 한다. 별도의 빈 DB를 쓰면 마이그레이션이 기본 데이터를 준비한다. 운영 계정과 통신하는 작업은 없다. Rust와 앱의 테스트 의존성, Python 3, Playwright, Chrome을 사용한다.

- `INTENT_CLASSIFIER_MODEL_DIR`에 배포한 분류기, 요청 해석 모델, E5 파일을 둔다. 서버 코드에 고정한 해시를 검증한다.
- `MAZIMI_GATE_PLANNER`는 127.0.0.1에 연결된 Ollama 주소다. 배포 모델의 이름과 digest를 검증한다. 모델을 교체할 때는 평가의 고정값도 의도적으로 변경해야 한다.
- `MAZIMI_TEST_CHROME`은 실행 가능한 Chrome 경로다. 브라우저 검사를 건너뛴 실행은 인정하지 않는다.
- 결과 디렉터리는 실행 첫 줄에 나온다. 평가 실행 시각과 Git 커밋을 함께 보관한다.

| 평가 결과 | 해석 |
| --- | --- |
| outcomes.json | 23개 회귀 사례에서 HTTP 요청, 대화 맥락, 대상 혜택, 도구 결과, 승인 카드와 실행 이력을 확인한다. 프로그램과 프로필은 합성이다. 잘못된 카드나 실행이 하나라도 있으면 실패한다. |
| browser.log | 앱 내 PDF와 기관 입력, 승인 및 접수 상태 처리 코드를 모의 페이지에서 확인한다. 실제 인증이나 접수 완료로 합산하지 않는다. |
| planner.json | 개발 세트 16건에 대한 플래너 단독 출력이다. 도구 이름과 인자 일치율을 각각 본다. |
| pipeline.json | 기존 v4 공개 절반의 전체 경로 평가다. 계획 비교이며 API 실행은 하지 않는다. `refusal_cases`는 거절, 무계획, 대상 선택을 합친 값이다. 거절률은 기대값이 refuse인 행끼리 따로 계산한다. |
| catalogue_replay | 별도 카탈로그 DB에서 아래 명령으로 실행한다. 3개 지역과 질문 6개에 실제 검색 도구를 호출한다. 카드와 상태를 기록한다. 관련성 또는 개인 자격을 자동으로 확정하지 않는다. |

운영 혜택을 재현하는 경우 시험용 계정이 없는 별도의 로컬 DB에 공개 혜택 목록과 청년 적합도 분류만 준비한다. `TEST_DATABASE_URL`을 이 DB로 설정한다. 프로필은 실행 시 생성하고 제거한다. 맥락을 미리 선택하거나 정답 프로그램을 넣지 않는다.

```sh
MAZIMI_GATE_REPORT="$PWD/catalogue-replay.json" cargo test -p api --test api_tests agent_cases::application_gate::catalogue_replay -- --ignored --exact --test-threads=1
```

### 검색 조건과 개인 접수 검증

같은 격리 환경에서 지역·학위·입학 단계·학기·개인 접수 조건을 함께 검사한다. 공개 목록의 현재 회차와 원문 대상 필드, 자격 규칙, 대상자·조건 검토, 접수처 검증 이력을 같은 시점으로 맞춘다. 실제 계정과 신청 내역은 가져오지 않는다. 고정한 모델과 분류기가 있는 환경에서 아래 명령을 실행한다.

```sh
MAZIMI_GATE_REPORT="$PWD/search-transfer.json" cargo test -p api --test api_tests agent_cases::application_gate::assistant_search_transfer_gate -- --ignored --exact --test-threads=1
```

첫 6개 대화는 기본 동작을 점검한다. `crates/api/tests/fixtures/assistant_search_transfer.json`의 추가 대화는 각 마지막 응답에서 도구, 지역, 학위, 지정 학기, 개인 접수 여부 등 해당 행에 적힌 조건을 평가한다. 교통비 전환은 이전 학업 조건이 사라져야 한다. `no_writes`는 변경 방지 항목이다. 추천 품질 점수에 합산하지 않는다. `grades`의 순서가 `transfer`와 일치하며, 계정의 혜택 상태 생성과 변경 실행은 모두 0이어야 한다.

실제 카드의 대상 판정은 정답을 정한 합성 공고로 따로 확인한다. `cargo test -p api --test api_tests agent_cases::application_gate:: -- --test-threads=1`은 기본 검사만 실행한다. 지역이 불분명한 경우와 불일치하는 경우, 학위에 따라 다른 학기, 개인 접수처의 유효 회차와 접수 방식 변경을 비교한다. 일치하는 공고도 함께 심어 모든 카드를 제거하는 구현을 걸러낸다.

추가 표본을 평가할 때는 첫 실행 전에 조건과 기대 결과를 고정한다. 사용자가 실제로 말한 문장과 개인정보는 저장소에 넣지 않는다. 이미 본 문항은 회귀 검사로 남기고 새 표본의 첫 결과를 수정 후 재실행과 구분한다. 신청 기간이 지나거나 신청처 검증이 만료되면 예상 카드 수가 달라질 수 있다.

실제 신청 완료는 기관이 확인한 동일 신청 건의 접수증이나 접수 상태로만 센다. 상세 링크, 파일명 발견, 브라우저 로딩, 초안 생성, 승인 화면, 제출 버튼을 누른 기록만으로는 완료 처리하지 않는다. 결과가 불명확하면 재전송 전에 기관의 접수 내역을 확인한다.

## 모델과 점검 코드가 함께 쓰는 읽기 전용 명령

[CLI-Anything](https://github.com/HKUDS/CLI-Anything)의 구조화된 출력과 실제 프로세스 테스트 방식을 적용했다. Python 3 표준 라이브러리만 쓴다. 호출자가 읽기 전용으로 준비한 파일을 표준 입력에 연결한다. 도구는 임의의 파일 경로, 명령, 인증정보, 기관 URL을 인수로 받지 않는다. 브라우저나 서버를 호출하지 않으며 MCP 서버 등록이나 운영 모델의 도구 권한 변경도 없다.

```sh
python3 scripts/ai/mazimi_cli.py --json describe
python3 scripts/ai/mazimi_cli.py --json coverage < routes.jsonl
python3 scripts/ai/mazimi_cli.py --json program --id "$PROGRAM_ID" < routes.jsonl
python3 scripts/ai/mazimi_cli.py --json evaluate < "$out/outcomes.json"
python3 scripts/ai/mazimi_cli.py --json plans < "$out/planner.json"
python3 scripts/ai/mazimi_cli.py --json plans < "$out/pipeline.json"
python3 -m unittest discover -s scripts/ai -p 'test*.py'
```

- `routes.jsonl`은 위의 Rust 예제 출력이다. 공고 제목, URL, 사용자 문장, 답변은 반환하지 않는다. 입력은 최대 64 MiB, 혜택별 한 줄은 최대 64 KiB다. 중복된 ID나 알 수 없는 경로는 거부한다.
- `candidate_files`에는 공고문도 포함된다. 공개 목록만으로 실제 파일을 열지 않는다. `next_read`가 `get_preparation`이면 로그인한 비서에서 해당 혜택의 최신 경로와 사용자 선택을 확인할 수 있다는 뜻이다. 인증·입력·제출은 실행하지 않는다.
- `version=1`에서 `ok`는 입력을 처리했는지를 알려 준다. 종료 코드 2는 입력 오류다. `evaluate`는 실패 행이나 상태 변경 또는 승인 동작 실행이 있으면 `gate_passed=false`와 코드 1을 반환한다. 원본 HTTP 실행과 채점은 Rust 테스트가 담당한다. 새 실행인지와 고정한 모델인지는 실행 스크립트가 검증한다.
- `plans`는 계획 채점의 분모를 구분한다. `refusal_cases`는 Rust의 비계획 사례 수이며 거절만 포함하지 않는다. 카드 채점 분모는 쓰기 요청 수다. 모델이 제안한 계획과 실제 실행 성공을 합산하지 않는다.
- `check-application-outcomes.sh`가 같은 실행 폴더에 `http-summary.json`, `planner-summary.json`, `pipeline-summary.json`도 남긴다. 브라우저 검사는 `tools/design`에 고정된 Playwright 의존성을 쓴다.
