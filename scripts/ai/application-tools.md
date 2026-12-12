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

## 웹

공식 접수처 링크는 신청서가 존재한다는 보장이 없다. 기기에서 호스트, 선택한 접수 경로, 사용자 선택 이후의 공고와 URL 변경을 검사한다. 로그인 인계 뒤에는 화면을 읽거나 스크립트를 실행하지 않는다. 모바일 사용자가 직접 작성 도우미를 열면 기존 프로필과 기기에 기억한 항목 중 필요한 값을 복사할 수 있다. 접수증 보관은 보관함에서 사용자가 고른 파일을 암호화하는 경로다. 접수 여부를 자동 변경하지 않는다.

운영 정책은 모든 기관에서 `can_autofill=false`와 `can_submit=false`를 유지한다. LH의 [청년전세임대 안내](https://apply.lh.or.kr/lhapply/cm/cntnts/cntntsView.do?cntntsId=1138&mi=1171)와 [청약 연습](https://apply.lh.or.kr/lhapply/cm/cntnts/cntntsView.do?cntntsId=1237&mi=1309)은 절차를 파악하는 데 썼다. [자동 접근 제한](https://apply.lh.or.kr/robots.txt)이 있는 로그인이나 파일 경로는 수집하지 않는다.

## 대행 연동 모의 시험

`lib/formFill/webSession.ts`는 기관이 인증 요청, 접수 내역 사전 검토, 동일 요청 중복 방지, 접수증 대조를 지원하는 경우를 위한 인터페이스다. 운영 앱에서는 이 인터페이스를 구현한 기관이 없다. 테스트는 브라우저의 모든 네트워크 요청을 가로채고 가상 기관 주소의 한 페이지에서만 진행한다. 기기 화면에 보인 값과 제출 직전 값이 다르면 중단한다. 접수 응답을 잃으면 같은 시도에 대한 접수증만 조회한다. 운영 연동에는 실제 기관의 지원, 승인된 접수 범위, 만료와 계정 연결, 앱 재시작에도 유지되는 기관 측 중복 방지와 결과 조회가 필요하다.

```sh
cargo test -p api --test api_tests -- link_resolver_cases agent_cases::apply_journey
cd apps/mobile
node scripts/check-agent-forms.cjs
MAZIMI_TEST_CHROME=/path/to/chromium node scripts/check-application-web.cjs
```

브라우저 시험에는 Playwright가 필요하다. `MAZIMI_MOCK_OUTPUT`을 지정하면 지정한 로컬 폴더에 가상 기관의 인증 대기, 제출 전 검토, 접수증 화면을 기록한다.
