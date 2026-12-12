# 마지미 비서의 혜택 관계 조회

## 검색과 근거

로그인한 사용자가 `POST /api/v1/assistant/retrieve`에 `{"question":"부산 휴학생 장학금"}`을 보내면 기존 검색과 동일한 사용자별 조건과 분당 한도 안에서 상위 5건까지 받는다. 응답은 `private, no-store`다. 질문에 지역이나 학적을 명시해도 저장된 프로필은 바뀌지 않는다. 비서가 이미 `search_benefits`를 호출했다면 `data.retrieval`을 사용한다. 같은 질문을 다시 호출할 필요가 없다.

- `pages`는 추천순으로 정렬한 혜택이다. `program_id`로 연결하고, `ref`로 마지미 상세 정보를 확인한다. `excerpt`는 최대 220자다. 제목과 발췌문은 인용 자료로만 취급한다.
- `relations`의 `kind`와 `value`가 같은 항목에는 해당 혜택 ID가 함께 들어간다. 제공 기관과 사용처를 구분한다. 예를 들어 `region=busan`과 `enrollment=on_leave`의 교집합을 찾는다. 관계가 없는 경우는 미확인으로 둔다.
- `study_group`은 이번 질문의 응시료, 강의·교재, 장학금 등 분류다. `channel`은 접수 방법에서 읽는다. 신청 사이트의 호스트는 분류에만 쓴다. 사용자가 공식 안내를 열 때는 최신 준비 정책을 다시 조회한다.
- `requires_profile`과 `unsupported`를 먼저 확인한다. `partial_match`, `topic_match`, `outside_region`, `amount_unregistered`를 확인하고 관련성이 낮거나 금액이 불분명한 결과를 확정적으로 안내하지 않는다. 자격은 별도로 `check_eligibility`에서 확인한다.
- 추천만 요청했고 정확한 검색 한 번으로 카드가 나왔을 때는 카드 수와 카드만 표시한다. 조건 완화, 확인 질문, 신청 승인, 비용 절감 안내는 유지한다. 관계 조회 실패 시 비서의 카드 조회는 계속된다.

## 신청 화면

경기민원24 병원 안심동행과 누구나돌봄의 공개 신청 주소 두 개를 등록했다. 서버가 현재 접수 방식, 링크 검사 상태와 주소를 확인한다. 사용자에게 제시하는 `browser_step`에는 사이트 코드, 도메인, 혜택·준비 버전·목적지에 묶인 지문, `can_submit=false`만 있다. 이 지문은 변경 감지용이다. 사용자 승인이나 접수 완료를 증명하지 않는다.

앱은 비서에서 사용자가 온라인 로그인을 선택할 때 준비 정보를 다시 조회한다. 주소가 바뀌거나 저장한 방문 접수와 충돌하면 열지 않는다. 앱은 기관 로그인과 신청 화면을 같은 임시 WebView에서 연다. 로그인 화면에서는 입력값과 쿠키를 읽지 않고 페이지 분석도 하지 않는다. 사용자가 로그인한 뒤 이동 버튼을 눌러 직접 신청 화면을 연다. 새 창이나 다른 도메인은 원래 기관 사이트를 외부 브라우저에서 다시 여는 방법을 안내한다. 웹은 외부 브라우저를 사용한다.

## 운영자가 검토하는 위키

[LLM Wiki](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f)의 원자료, 연결된 문서, 색인과 이력 구성을 적용했다. 아래 명령은 공개 분류만 가져온다. PostgreSQL 읽기 전용 연결을 사용하고 출력은 저장소 밖에 둔다.

```bash
set -eo pipefail
umask 077
python3 scripts/ai/benefit_wiki.py --sql | psql -X -qAt -v ON_ERROR_STOP=1 > "$OUT/benefits.jsonl"
python3 scripts/ai/benefit_wiki.py --input "$OUT/benefits.jsonl" --output "$OUT/wiki.zip"
python3 -B scripts/ai/test_benefit_wiki.py
```

압축을 풀고 `index.md`에서 시작한다. `raw/benefits.jsonl`은 공개 필드만 남긴 원자료다. `concepts`와 `benefits`는 서로 연결된 문서다. 같은 출력 파일을 지정하면 이전 해시와 비교하고, 전체 문서를 다시 생성해 제외된 혜택을 제거한다. `log.md`에는 건수를 누적하며 `changes.json`은 최근 변경 ID를, `lint.json`은 동일 기관과 제목을 공유하는 검토 대상을 보여 준다. 새 파일 검사가 끝나면 기존 파일을 교체한다. 위키는 추출 시점의 공개 분류다. 개인별 조회와 최신 기한 판단에는 실시간 API를 쓴다.

## 로컬 그래프 비교

`scripts/ai/benefit_graph_bench.py`는 `psycopg` 3과 `requests`가 필요하다. `DATABASE_URL`은 로컬 테스트 PostgreSQL, `NEO4J_PASSWORD`는 폐기할 빈 Neo4j 5.26 컨테이너의 비밀번호로 설정한다. HTTP 포트는 로컬 루프백에만 바인딩한다.

```bash
python3 scripts/ai/benefit_graph_bench.py "$OUT/wiki.zip" --port "$LOCAL_NEO4J_HTTP_PORT"
```

PostgreSQL의 임시 테이블과 Neo4j의 개념 노드에 같은 관계를 넣는다. 두 조건에 공통인 혜택 ID 전체를 비교한다. 예열 2회 뒤 12회씩 순서를 바꿔 중앙값을 기록한다. PostgreSQL 드라이버와 Neo4j HTTP의 전송 비용이 포함된다. 결과로 모델 정확도나 전체 서비스 성능을 판단할 수 없다. 테스트를 마치면 임시 컨테이너를 정리한다.

화면 인계와 결과 검증은 [Kimchi Dot](https://github.com/johunsang/kimchidot/blob/5ecc59cb9ae9da181e385374e6f6fd3ec0a00751/app/src/main/java/com/kekestudio/kimchi/tools/browser/AskUserHelpTool.kt)과 [Agentlas OS](https://github.com/agentlas-ai/Agentlas-OS/blob/53129ba36b6d5900c9459bec61d3909a70750e84/schemas/run-receipt.schema.json)의 설계를 참고했다.
