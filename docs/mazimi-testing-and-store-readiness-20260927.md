# 마지미 테스트와 앱스토어 준비 상태

## 2026년 12월 20일 확인

| 대상 | 상태 |
| --- | --- |
| iOS 1.0.1 (14) | [TestFlight 내부 테스트](https://appstoreconnect.apple.com/apps/6819505468/testflight/ios) 진행 중 · [빌드](https://expo.dev/accounts/mazimi/projects/majimi/builds/419761f8-39bf-440c-a3d9-abf17fd3c70a) |
| Android 1.0.1 (15) | [팀 설치용 APK](https://expo.dev/accounts/mazimi/projects/majimi/builds/4121420a-e794-4c10-91fd-d8231c5e5f98) 서명, 가상 기기 설치와 홈 로딩 확인 |
| OTA 업데이트 | 2026-12-20에 커밋 `b48cde53`을 production 채널에 게시(그룹 `0a9cab6d`). 관심 혜택, 알림, 신청 이력과 신청 상세의 불러오는 중 화면이 들어 있고, 앱 버전 1.0.1 빌드가 모두 받음. 실제 기기 확인 전 |
| App Store | 심사 준비 중. 빌드 14, 지원 URL, 개인정보 처리방침 URL과 6.9형·6.5형 스크린샷 6장씩 연결 |
| Google Play | 휴대전화 스크린샷 6장, 아이콘과 그래픽 준비. 기존 iOS 우선 출시 순서 유지 |
| 웹 | [고객 지원](https://mazimi.168.138.36.235.sslip.io/support.html), [개인정보 처리방침](https://mazimi.168.138.36.235.sslip.io/privacy.html), [계정 삭제 안내](https://mazimi.168.138.36.235.sslip.io/delete-account.html) 공개 접근 확인 |

[팀 설치 방법](mazimi-team-guide.md) · [스크린샷과 문안](design/store/ko-KR/) · [화면 점검과 수정](../tools/team-qa/)

### OTA 업데이트 올리는 방법

- 푸시한 커밋을 `core.autocrlf=false`로 새로 받은 폴더에서 `npm ci`를 하고 올립니다. 개발 폴더에는 로컬 API 주소가 든 `apps/mobile/.env`가 있고, Windows에서는 줄바꿈이 바뀌어 pdf.js 파일이 원본과 달라집니다.
- `EXPO_NO_DOTENV=1`과 `EXPO_PUBLIC_API_URL`을 지정해 `npx expo export --platform ios --platform android`로 묶고, 결과 파일에 운영 API 주소만 있는지 확인합니다.
- 확인한 파일을 `eas update --branch production --environment production --input-dir dist --skip-bundler`로 게시합니다.

### 공개 전 확인 사항

1. 실제 기기에서 소셜 로그인 후 복귀, 푸시, 서류 선택·보관·공유와 계정 삭제를 확인합니다.
2. App Store Connect에서 비어 있는 항목을 채웁니다. 2026-12-20에 API로 조회했을 때 심사 연락처(이름, 전화번호, 이메일), 카테고리, 연령 등급 문답, 콘텐츠 권리 선언이 비어 있었고, 가격과 판매 국가도 설정되어 있지 않았습니다. 심사 계정, 스크린샷, 지원 URL, 개인정보 처리방침 URL과 수출 규정 응답은 들어 있습니다. 앱 개인정보 라벨은 API로 조회되지 않아 콘솔에서 확인합니다.
3. 개인정보처리방침에 설문 응답과 브랜드 즐겨찾기를 넣습니다. 두 정보는 회원별로 저장되는데(`benefit_survey_participation`, `user_brand_favorites`) 앱과 웹의 방침에 수집 항목과 보관 기간이 없습니다. 운영자 주소와 전화번호, 운영 DB 직접 접속 기록의 보관도 정합니다.
4. Play Console 계정과 권한, 서명된 정식 AAB, 데이터 보안과 [계정별 테스트 요건](https://support.google.com/googleplay/android-developer/answer/14151465?hl=ko)을 확인합니다.

## 이전 기록

아래 내용은 2026년 9월부터 12월 중순까지의 점검 이력입니다. 최신 설치 파일과 제출 상태는 위 표에서 확인할 수 있습니다.

### 당시 테스트 방법

- Windows Chrome/Edge: $MAZIMI_APP_URL
- 같은 주소를 iPhone Safari/Android Chrome에서도 열 수 있습니다. 웹 테스트는 실제 네이티브 앱 테스트를 대체하지 않습니다.
- 로그인 → 지역·학교 선택 → 혜택 탐색 → 신청 도우미(접수 방식·체크 목록·공식 안내 링크) → 신청 이력 순으로 확인합니다.
- 실제 신청처 열기는 외부 기관으로 이동합니다. 테스트할 때 접수 완료를 허위로 기록하거나 실제 기관에 시험 신청서를 보내지 않습니다.
- 앱은 신청서를 대신 작성하거나 기관에 제출하지 않습니다. 2026-10-02에 기관 연결 제출(Google Forms 커넥터)과 "신청 자료 자동 준비" 화면을 제거했습니다. 이전 검증 기록(`audits/submission-*.json`, `audits/*application-kit*.json`)은 이력으로만 남습니다.

### 이전 네이티브 설정

- Expo SDK 54 / React Native 앱 구조, iOS bundle identifier `kr.mazimi.app`, Android package `kr.mazimi.app`.
- `apps/mobile/eas.json`에 기기 테스트·preview·production 프로필이 있습니다.
- 기기/preview/production 빌드는 현재 오라클 API 주소를 명시하고 `.env.local`의 localhost가 포함되지 않도록 설정했습니다.
- 스토어 계정 상태(2026-12-08 확인).
  - App Store Connect에 마지미 앱(ascAppId `6819505468`)이 등록돼 있습니다. 역할은 우민성이 계정 소유자와 관리자, 박태정이 관리자, 이정서가 마케팅(마지미 앱만)입니다.
  - 12월 11일 당시 TestFlight에서 사용 가능했던 빌드는 11, 12, 13이고, Apple 로그인이 없는 빌드 2, 3, 5, 6, 7은 2026-12-11에 App Store Connect API로 만료시켰습니다. 2026-12-10에는 커밋 `3e3c74b7`로 만든 EAS production 빌드 1.0.1(빌드 12)을 EAS Submit으로 App Store Connect에 제출했습니다. 2026-12-18에는 커밋 `8c27181c`까지의 앱 코드로 EAS production 빌드 1.0.1(빌드 13, 빌드 ID `39a04d87`)을 만들어 EAS Submit으로 올렸습니다. 2026-12-13의 권한 축소와 개인정보 manifest 수정은 네이티브 설정이라 OTA로 보낼 수 없어서, 이 빌드부터 들어갑니다. 새 네이티브 모듈은 없어서 앱 버전은 1.0.1 그대로입니다. 빌드 13은 App Store Connect에서 처리를 마쳤고(VALID), 같은 날 App Store 버전 1.0.1에 연결했습니다. 심사에는 아직 제출하지 않았습니다. 빌드를 올리면 Apple이 "The uploaded build for 마지미 has one or more issues" 메일(ITMS-90725, SDK version issue)을 보냅니다. 이 메일은 업로드를 막지 않는 경고입니다. 지금 빌드는 iOS 26.0 SDK로 만들고, 2027년 4월부터는 iOS 27 SDK(Xcode 27) 이상으로 만든 빌드만 올리거나 심사에 낼 수 있습니다. 그 전에 EAS 빌드 이미지를 Xcode 27로 올리고, 필요하면 Expo SDK도 함께 올립니다. 같은 날 App Store Connect API(키 `A9QAZ8227Z`, `~/.appstoreconnect/private_keys/`)로 조회한 상태는 다음과 같습니다. iOS 앱 버전은 1.0.1이고 "제출 준비 중"이며, 출시 방식은 승인 후 자동 출시입니다. 한국어(ko) 제품 페이지에는 설명, 키워드, 프로모션 문구와 iPhone 6.1인치 스크린샷 7장이 있습니다. 심사 정보에는 심사 전용 Google 계정과 Google 로그인 안내 메모가 있습니다. 비어 있는 필수 항목은 Support URL, 개인정보처리방침 URL, 카테고리, 연령 등급 문답, 콘텐츠 권리 선언, 가격과 판매 국가, 심사 연락처(이름, 전화, 이메일)입니다. 앱의 기본 언어는 2026-12-18에 한국어(ko)로 바꾸고, 비어 있던 en-US 제품 페이지를 지워 한국어 페이지만 남겼습니다. 스크린샷은 6.1인치만 있어 제출에 필요한 6.9인치 또는 6.5인치 iPhone 크기가 없습니다. 앱 개인정보 라벨은 API로 조회되지 않아 콘솔에서 확인합니다. iPad는 지원하지 않습니다(`supportsTablet: false`).
  - Google Play Console에서 박태정 계정이 접근할 수 있는 개발자 계정은 "Taejeong Park" 개인 계정 하나이고, 마지미 앱은 아직 만들어지지 않았습니다. Android production AAB도 아직 빌드한 적이 없습니다. 개인 계정이라 비공개 테스트 요건(테스터 12명, 14일)이 적용되는 쪽으로 봅니다.
  - 이 개발자 계정에는 메디테이블 앱도 들어 있습니다. 이정서(2026-12-08)와 우민성(2026-12-09, 부산대 Google 계정)을 계정 관리자(전체 권한)로 초대했고, 각자 초대 메일을 수락하기 전까지 상태는 "초대 전송됨"입니다.
  - 출시는 App Store를 먼저 하고, Play 스토어 앱 생성과 비공개 테스트는 iOS 출시 뒤로 미룹니다(2026-12-08 결정).
- iOS 시뮬레이터를 Windows에서 직접 실행하는 방식은 아닙니다. EAS 클라우드 빌드/제출은 Windows에서도 가능하며, 실제 설치 테스트에는 iPhone이 필요합니다. [Expo EAS 제출](https://docs.expo.dev/submit/ios/)

### 이전 Android APK 빌드

Android preview 빌드를 배포하고 있습니다. 최신 버전은 팀원 문서에서 확인합니다. APK 다운로드 링크, 설치·테스트 순서와 팀원 재빌드 명령은 **[팀원 설치·테스트·개발 안내](mazimi-team-guide.md)**에서 관리합니다.

12월 10일 기준 APK는 2026-12-10에 커밋 `33930b2f`로 빌드한 preview APK 1.0.1(versionCode 14, 빌드 ID `ce86031a`)이고, 앱 코드는 TestFlight 빌드 12와 같습니다. 팀원 문서의 다운로드 링크는 아직 2026-10-02 APK(versionCode 4)를 가리킵니다.

팀원 문서에 연결한 빌드 검증 기록에 빌드 ID, 소스 커밋과 파일 SHA-256을 남깁니다. 파일 무결성과 운영 API 주소 포함을 확인했으며 실기기 설치·로그인·신청 흐름 검증은 아직 남아 있습니다.

### 당시 출시 전 확인 항목

1. Apple Developer 계정·서명·App Store Connect 설정, 배포 빌드, iPhone 실기기 로그인·파일 선택/공유·알림·계정 탈퇴 테스트.
2. Apple 심사 4.8의 요건을 만족하는 로그인 수단. Sign in with Apple은 코드에 들어갔습니다(커밋 `711d485c`: iOS 로그인, 서버의 identity token 검증, 회원 탈퇴 시 Apple 권한 철회). 운영 서버 `.env.production`에는 `APPLE_TEAM_ID`, `APPLE_KEY_ID`, `APPLE_PRIVATE_KEY` 값이 들어 있습니다(2026-12-09 확인). 서버 쪽은 운영에 배포됐고(5번), 남은 일은 Apple 로그인이 들어간 새 iOS 빌드를 iPhone에서 확인하는 것입니다. [Apple 4.8](https://developer.apple.com/app-store/review/guidelines/#login-services)
3. 실제 연락 가능한 앱 내 지원 경로와 Support URL. 사용자의 기존 요청에 따라 문의 창구는 아직 운영하지 않습니다. 정식 출시 전에는 이 부분이 바뀌어야 합니다. [Apple 1.5](https://developer.apple.com/app-store/review/guidelines/#developer-information)
4. 심사자가 이용할 계정/접근 방법, 스크린샷·설명·개인정보 수집 항목 신고·공개 개인정보처리방침 URL. 출시 설명과 스크린샷에 "자동신청·자동 입력·대리 제출" 표현을 쓰지 않습니다. 앱이 하는 일은 공식 신청처 안내, 본인 입력용 체크 목록, 사용자가 직접 기록하는 신청 이력, 기기 내 서류 보관입니다.
5. 약관과 개인정보처리방침의 빈 값과 코드 과제(2026-12-08 점검). 운영자와 대표자(이정서), 문의 이메일(mazimizimi@gmail.com), 개인정보 보호책임자(박태정)는 2026-12-09에 `apps/mobile/constants/legal.ts`에 넣었습니다. 주소와 전화번호는 아직 없으며, 빈 값의 줄은 화면에 나오지 않습니다. 출시 전에 할 작업은 운영 DB 직접 접속(Supabase) 기록의 1년 보관입니다. 관리자 API 접속 기록, 푸시 발송 결과 정리, 새 혜택 알림 끔, 메인 도메인 웹 회원 화면의 앱 웹 이동은 12-09 배포에 들어갔습니다. 마이그레이션은 `deploy.sh`가 적용하며, 운영 DB의 `_sqlx_migrations`에서 `20261208000001`-`20261208000003`이 있는지와 웹 컨테이너가 `.env.production`의 `APP_DOMAIN`을 받는지는 따로 확인합니다. 은행 예금, 적금, 대출 상품은 앱에서 내렸고(커밋 `cb059872`), AI 비서 대화 학습은 동의로 정하며 개인정보처리방침 2026-12-09판에 적었습니다(커밋 `e458d662`). 동의는 마이페이지 설정의 토글과 계정 관리의 AI 비서 학습 데이터 활용 화면에서 바꿉니다. 2026-12-10에 "마지미 UI 검토안"을 반영하면서 동의 팝업과 설정 화면의 목적 문구가 "AI 학습 및 서비스 개선"이 됐고, 방침과 상세 안내도 이 문구에 맞춰 동의한 대화를 AI 비서 모델 학습과 답변 품질 점검, 오류 분석에 쓴다고 적었습니다. 같은 반영으로 방침 제2조에 군 복무 상태와 대학 인증 요청 기록(학교 이름, 교육 과정, 요청 시각, 확인 결과와 시각)을, 제3조에 대학 인증 요청 기록의 보관 기간(회원 탈퇴 시까지)을 넣었습니다. 이 항목들은 2026-12-09 공고 뒤에 더했지만 앱 출시 전이라 다시 공고하지 않고 2026-12-09판에 넣었으며, 같은 이유로 동의 문구 버전(`AI_TRAINING_CONSENT_VERSION`, `assistant_training_consent_version()`)도 1로 둡니다. 출시 뒤에 목적이나 항목을 바꾸면 방침 제16조대로 공고하고 동의 문구 버전을 올립니다. 같은 반영으로 마이그레이션 `20261210000001`-`20261210000003`(군 복무 상태, 신청 이력 숨김, 대학 인증 요청)이 추가됐습니다. 이 판은 2026-12-09 공고, 2026-12-13 시행이고, 방침의 날짜와 배포 순서는 `docs/oracle-runbook.md`에 있습니다. 운영 서버는 2026-12-10 21:23 KST에 `3e3c74b7`로 `deploy.sh`를 실행해 API, 워커, 웹을 다시 띄웠고, 마이그레이션 `20261210000001`-`20261210000003`도 이때 적용했습니다(`/api/ready`의 db와 schema 모두 true). 운영 서버의 배포 checkout은 추적 브랜치가 설정돼 있지 않아서 `git pull` 대신 `git fetch origin main`과 `git merge --ff-only FETCH_HEAD`로 갱신합니다. `runtimeVersion`은 `appVersion`(1.0.1) 정책이라 OTA는 1.0.1 빌드 전부에 내려갑니다. Sign in with Apple의 네이티브 모듈이 없는 iOS 빌드는 모두 만료시켰으므로, 화면 코드만 바꾼 변경은 `production` 채널 OTA로 보냅니다. 2026-12-11에 커밋 `9f0c8a7b`의 약관 동의 화면을 OTA(update group `51724116`)로 보냈습니다. 같은 날 커밋 `c7178069`의 화면 수정(하단 탭 여백, 홈 배너 한 장씩 넘기기, 좁은 화면의 마감 임박 카드, 이어 신청 팝업 조건, 로그인 버튼을 덮던 빈 영역, AI 학습 동의 설정의 재시도 배너 중복)도 OTA(update group `9ebb1f5b`)로 보냈습니다. 2026-12-12에는 로그인 뒤 약관 동의와 서버 동의 기록, 동의하지 않은 새 계정 삭제, 홈 로딩 스켈레톤, 좁은 화면에서 카드 상태 배지가 구분선을 넘던 문제의 수정을 OTA(update group `c0b5d3ee`)로 보냈습니다. 서버를 먼저 배포한 뒤 보냈으므로, 업데이트를 받은 기존 회원은 서버에 동의 기록이 없어 약관 동의 화면을 한 번 봅니다. 이어서 홈 B안(블록 사이 24, "추천 혜택 전체 보기" 글자 버튼, 비서 첫 장 배너와 통일한 배너 형식)과 카드 자격 상태 배지의 짧은 문구(모두 충족, 직접 확인, 미충족, 확인 필요, 일부 맞음)를 OTA(update group `e6c8a8f2`, 커밋 `1aaa0e77`)로 보냈습니다. 2026-12-13에는 안드로이드에서 하단 고정 바(혜택 상세, 온보딩, 신청 준비, 서류 작성, 로그인)가 내비게이션 바에 붙던 여백을 고치고, 이미 운영 서버에 배포된 main(커밋 `f37c7465`까지의 AI 답변 신고, 신청 채널 안내, PDF 가져오기 등)과 앱을 맞추는 OTA(update group `cf3319fa`, 커밋 `27f43c7e`)를 보냈습니다. 같은 날 갤럭시 S25 실기기 QA에서는 출시 차단 이슈가 없었고, 새 가입·로그인 뒤 약관 동의·미동의 새 계정 삭제·실제 탈퇴는 테스트 계정이 없어 확인하지 못했습니다. 같은 날 개인정보처리방침 시행일을 2026-12-13으로 맞춘 서버(커밋 `b8bbc932`, 마이그레이션 `20261213100001` 적용)를 운영에 배포하고, 같은 커밋으로 OTA(update group `762aa463`)를 보냈습니다. 서버 디스크 여유가 13GB라 이 배포는 `DEPLOY_MIN_FREE_GB=12`로 실행했습니다. 이어서 안드로이드에서 키보드가 올라올 때 비서·온보딩·내 정보 수정 입력창이 함께 올라오게 한 OTA(update group `6dde506f`, 커밋 `c64196dc`)를 보냈습니다. 이 커밋의 GitHub CI는 `cargo audit`를 포함해 모두 통과했습니다. lettre 취약점(RUSTSEC-2026-0665~0669)은 2026-12-11에 lettre를 0.11.26으로 올려 해소했습니다(커밋 `4598099b`). 네이티브 모듈을 더하는 빌드는 앱 버전을 함께 올려 OTA가 모듈이 없는 빌드에 가지 않게 합니다. 2026-10-02 APK(versionCode 4)를 쓰는 팀원은 2026-12-10 APK로 덮어 설치해야 합니다. 필수 약관 동의(만 14세 확인, 이용약관, 개인정보 처리 안내)는 소셜 로그인 뒤 계정마다 서버의 `terms_consents` 테이블(마이그레이션 `20261211000001`, `GET/PUT /api/v1/my/terms-consent`)에 버전과 시각을 남기며, 이 마이그레이션은 2026-12-12 운영 배포(커밋 `3735d7cd`)에서 적용했습니다. 동의 화면을 동의하지 않고 나가면(뒤로 가기, 동의하지 않고 로그아웃) 로그인 응답이 새 계정(`is_new`)이라고 한 계정은 회원 탈퇴 API로 삭제한 뒤 로그아웃하고, 기존 회원은 로그아웃만 합니다. 동의 화면에서 앱을 닫았거나 삭제 요청이 실패한 계정은 워커의 개인정보 보관 정리 작업(매시 50분)이 가입 후 7일이 지나면 지웁니다. 이 작업은 동의 기록과 생년이 모두 없는 계정 가운데 `_sqlx_migrations`에 남은 `20261211000001`의 적용 시각 뒤에 가입한 계정만 지우므로, 이 마이그레이션 전에 가입한 회원은 남습니다. 개인정보처리방침에는 제2조와 제3조에 약관 동의 기록과 보관 기간을, 제4조에 동의하지 않은 새 계정의 삭제를, 제13조에 동의 기록의 보관 위치를 적었고, 이용약관 제3조는 회원가입(소셜 로그인) 때 동의하면 효력이 생긴다고 적었습니다. 이 문구는 2026-12-09판에 넣었으며, 동의 버전(`TERMS_VERSION`, `PRIVACY_VERSION`, 2026-12-08)을 올릴지는 운영자가 정합니다.

TestFlight는 정식 App Store 공개 전에 iPhone에 설치해 확인하는 경로입니다. 유료 Apple Developer 계정이 필요하며 외부 테스터 배포에는 Beta App Review가 적용될 수 있습니다. [Expo TestFlight](https://docs.expo.dev/submit/testflight/), [Apple 앱 검토](https://developer.apple.com/app-store/review/).
