# 마지미 테스트와 앱스토어 준비 상태

2026-09-27 확인. **Windows 웹 테스트는 가능하며, App Store 정식 출시 준비가 모두 끝난 상태는 아닙니다.**

## 지금 테스트

- Windows Chrome/Edge: $MAZIMI_APP_URL
- 같은 주소를 iPhone Safari/Android Chrome에서도 열 수 있습니다. 웹 테스트는 실제 네이티브 앱 테스트를 대체하지 않습니다.
- 로그인 → 지역·학교 선택 → 혜택 탐색 → 신청 도우미(접수 방식·체크 목록·공식 안내 링크) → 신청 이력 순으로 확인합니다.
- 실제 신청처 열기는 외부 기관으로 이동합니다. 테스트할 때 접수 완료를 허위로 기록하거나 실제 기관에 시험 신청서를 보내지 않습니다.
- 앱은 신청서를 대신 작성하거나 기관에 제출하지 않습니다. 2026-10-02에 기관 연결 제출(Google Forms 커넥터)과 "신청 자료 자동 준비" 화면을 제거했습니다. 이전 검증 기록(`audits/submission-*.json`, `audits/*application-kit*.json`)은 이력으로만 남습니다.

## 현재 확인된 네이티브 설정

- Expo SDK 54 / React Native 앱 구조, iOS bundle identifier `kr.mazimi.app`, Android package `kr.mazimi.app`.
- `apps/mobile/eas.json`에 기기 테스트·preview·production 프로필이 있습니다.
- 기기/preview/production 빌드는 현재 오라클 API 주소를 명시하고 `.env.local`의 localhost가 포함되지 않도록 설정했습니다.
- 스토어 계정 상태(2026-12-08 확인).
  - App Store Connect에 마지미 앱(ascAppId `6819505468`)이 등록돼 있습니다. 역할은 우민성이 계정 소유자와 관리자, 박태정이 관리자, 이정서가 마케팅(마지미 앱만)입니다.
  - TestFlight에서 쓸 수 있는 빌드는 11과 12이고, Apple 로그인이 없는 빌드 2, 3, 5, 6, 7은 2026-12-11에 App Store Connect API로 만료시켰습니다. 2026-12-10에는 커밋 `3e3c74b7`로 만든 EAS production 빌드 1.0.1(빌드 12)을 EAS Submit으로 App Store Connect에 제출했습니다. App Store의 iOS 앱 버전은 1.0이고 "제출 준비 중"이며, 빌드가 아직 연결되지 않았습니다. 빌드 버전이 1.0.1이므로 제출 전에 App Store 버전 번호를 1.0.1로 맞춰야 합니다. 제품 페이지 설명, 키워드, 심사용 로그인 정보는 비어 있고, 출시 방식은 "자동으로 버전 출시"입니다.
  - Google Play Console에서 박태정 계정이 접근할 수 있는 개발자 계정은 "Taejeong Park" 개인 계정 하나이고, 마지미 앱은 아직 만들어지지 않았습니다. Android production AAB도 아직 빌드한 적이 없습니다. 개인 계정이라 비공개 테스트 요건(테스터 12명, 14일)이 적용되는 쪽으로 봅니다.
  - 이 개발자 계정에는 메디테이블 앱도 들어 있습니다. 이정서(2026-12-08)와 우민성(2026-12-09, 부산대 Google 계정)을 계정 관리자(전체 권한)로 초대했고, 각자 초대 메일을 수락하기 전까지 상태는 "초대 전송됨"입니다.
  - 출시는 App Store를 먼저 하고, Play 스토어 앱 생성과 비공개 테스트는 iOS 출시 뒤로 미룹니다(2026-12-08 결정).
- iOS 시뮬레이터를 Windows에서 직접 실행하는 방식은 아닙니다. EAS 클라우드 빌드/제출은 Windows에서도 가능하며, 실제 설치 테스트에는 iPhone이 필요합니다. [Expo EAS 제출](https://docs.expo.dev/submit/ios/)

## 팀원 Android APK 빌드 (2026-10-02 갱신)

Android preview 빌드를 배포하고 있습니다. 최신 버전은 팀원 문서에서 확인합니다. APK 다운로드 링크, 설치·테스트 순서와 팀원 재빌드 명령은 **[팀원 설치·테스트·개발 안내](mazimi-team-guide.md)**에서 관리합니다.

가장 최근 APK는 2026-12-10에 커밋 `33930b2f`로 빌드한 preview APK 1.0.1(versionCode 14, 빌드 ID `ce86031a`)이고, 앱 코드는 TestFlight 빌드 12와 같습니다. 팀원 문서의 다운로드 링크는 아직 2026-10-02 APK(versionCode 4)를 가리킵니다.

팀원 문서에 연결한 빌드 검증 기록에 빌드 ID, 소스 커밋과 파일 SHA-256을 남깁니다. 파일 무결성과 운영 API 주소 포함을 확인했으며 실기기 설치·로그인·신청 흐름 검증은 아직 남아 있습니다.

## 출시 전 남은 실제 항목

1. Apple Developer 계정·서명·App Store Connect 설정, 배포 빌드, iPhone 실기기 로그인·파일 선택/공유·알림·계정 탈퇴 테스트.
2. Apple 심사 4.8의 요건을 만족하는 로그인 수단. Sign in with Apple은 코드에 들어갔습니다(커밋 `711d485c`: iOS 로그인, 서버의 identity token 검증, 회원 탈퇴 시 Apple 권한 철회). 운영 서버 `.env.production`에는 `APPLE_TEAM_ID`, `APPLE_KEY_ID`, `APPLE_PRIVATE_KEY` 값이 들어 있습니다(2026-12-09 확인). 서버 쪽은 운영에 배포됐고(5번), 남은 일은 Apple 로그인이 들어간 새 iOS 빌드를 iPhone에서 확인하는 것입니다. [Apple 4.8](https://developer.apple.com/app-store/review/guidelines/#login-services)
3. 실제 연락 가능한 앱 내 지원 경로와 Support URL. 사용자의 기존 요청에 따라 문의 창구는 아직 운영하지 않습니다. 정식 출시 전에는 이 부분이 바뀌어야 합니다. [Apple 1.5](https://developer.apple.com/app-store/review/guidelines/#developer-information)
4. 심사자가 이용할 계정/접근 방법, 스크린샷·설명·개인정보 수집 항목 신고·공개 개인정보처리방침 URL. 출시 설명과 스크린샷에 "자동신청·자동 입력·대리 제출" 표현을 쓰지 않습니다. 앱이 하는 일은 공식 신청처 안내, 본인 입력용 체크 목록, 사용자가 직접 기록하는 신청 이력, 기기 내 서류 보관입니다.
5. 약관과 개인정보처리방침의 빈 값과 코드 과제(2026-12-08 점검). 운영자와 대표자(이정서), 문의 이메일(mazimizimi@gmail.com), 개인정보 보호책임자(박태정)는 2026-12-09에 `apps/mobile/constants/legal.ts`에 넣었습니다. 주소와 전화번호는 아직 없으며, 빈 값의 줄은 화면에 나오지 않습니다. 출시 전에 할 작업은 운영 DB 직접 접속(Supabase) 기록의 1년 보관입니다. 관리자 API 접속 기록, 푸시 발송 결과 정리, 새 혜택 알림 끔, 메인 도메인 웹 회원 화면의 앱 웹 이동은 12-09 배포에 들어갔습니다. 마이그레이션은 `deploy.sh`가 적용하며, 운영 DB의 `_sqlx_migrations`에서 `20261208000001`-`20261208000003`이 있는지와 웹 컨테이너가 `.env.production`의 `APP_DOMAIN`을 받는지는 따로 확인합니다. 은행 예금, 적금, 대출 상품은 앱에서 내렸고(커밋 `cb059872`), AI 비서 대화 학습은 동의로 정하며 개인정보처리방침 2026-12-09판에 적었습니다(커밋 `e458d662`). 동의는 마이페이지 설정의 토글과 계정 관리의 AI 비서 학습 데이터 활용 화면에서 바꿉니다. 2026-12-10에 "마지미 UI 검토안"을 반영하면서 동의 팝업과 설정 화면의 목적 문구가 "AI 학습 및 서비스 개선"이 됐고, 방침과 상세 안내도 이 문구에 맞춰 동의한 대화를 AI 비서 모델 학습과 답변 품질 점검, 오류 분석에 쓴다고 적었습니다. 같은 반영으로 방침 제2조에 군 복무 상태와 대학 인증 요청 기록(학교 이름, 교육 과정, 요청 시각, 확인 결과와 시각)을, 제3조에 대학 인증 요청 기록의 보관 기간(회원 탈퇴 시까지)을 넣었습니다. 이 항목들은 2026-12-09 공고 뒤에 더했지만 앱 출시 전이라 다시 공고하지 않고 2026-12-09판에 넣었으며, 같은 이유로 동의 문구 버전(`AI_TRAINING_CONSENT_VERSION`, `assistant_training_consent_version()`)도 1로 둡니다. 출시 뒤에 목적이나 항목을 바꾸면 방침 제16조대로 공고하고 동의 문구 버전을 올립니다. 같은 반영으로 마이그레이션 `20261210000001`-`20261210000003`(군 복무 상태, 신청 이력 숨김, 대학 인증 요청)이 추가됐습니다. 이 판은 2026-12-09 공고, 2026-12-16 시행이고, 배포 절차는 `docs/oracle-runbook.md`에 있습니다. 운영 서버는 2026-12-10 21:23 KST에 `3e3c74b7`로 `deploy.sh`를 실행해 API, 워커, 웹을 다시 띄웠고, 마이그레이션 `20261210000001`-`20261210000003`도 이때 적용했습니다(`/api/ready`의 db와 schema 모두 true). 운영 서버의 배포 checkout은 추적 브랜치가 설정돼 있지 않아서 `git pull` 대신 `git fetch origin main`과 `git merge --ff-only FETCH_HEAD`로 갱신합니다. `runtimeVersion`은 `appVersion`(1.0.1) 정책이라 OTA는 1.0.1 빌드 전부에 내려갑니다. Sign in with Apple의 네이티브 모듈이 없는 iOS 빌드는 모두 만료시켰으므로, 화면 코드만 바꾼 변경은 `production` 채널 OTA로 보냅니다. 2026-12-11에 커밋 `9f0c8a7b`의 약관 동의 화면을 OTA(update group `51724116`)로 보냈습니다. 같은 날 커밋 `c7178069`의 화면 수정(하단 탭 여백, 홈 배너 한 장씩 넘기기, 좁은 화면의 마감 임박 카드, 이어 신청 팝업 조건, 로그인 버튼을 덮던 빈 영역, AI 학습 동의 설정의 재시도 배너 중복)도 OTA(update group `9ebb1f5b`)로 보냈습니다. 이 커밋에서 모바일 CI는 통과했고, Rust lint 작업은 lettre 0.11.24의 취약점(RUSTSEC-2026-0665~0669, 12-09 공개) 때문에 `cargo audit`에서 실패했습니다. 네이티브 모듈을 더하는 빌드는 앱 버전을 함께 올려 OTA가 모듈이 없는 빌드에 가지 않게 합니다. 2026-10-02 APK(versionCode 4)를 쓰는 팀원은 2026-12-10 APK로 덮어 설치해야 합니다.

TestFlight는 정식 App Store 공개 전에 iPhone에 설치해 확인하는 경로입니다. 유료 Apple Developer 계정이 필요하며 외부 테스터 배포에는 Beta App Review가 적용될 수 있습니다. [Expo TestFlight](https://docs.expo.dev/submit/testflight/), [Apple 앱 검토](https://developer.apple.com/app-store/review/).
