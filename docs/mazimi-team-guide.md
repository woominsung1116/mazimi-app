# 마지미 팀원 설치·테스트·개발 안내

2026년 12월 20일 갱신 · 앱 1.0.1

## 지금 바로 확인하기

| 용도 | 열기 |
| --- | --- |
| iPhone | 팀 초대를 받은 Apple 계정으로 TestFlight를 열어 빌드 14 설치 · [빌드 기록](https://expo.dev/accounts/mazimi/projects/majimi/builds/419761f8-39bf-440c-a3d9-abf17fd3c70a) |
| Android | [빌드 15 설치 페이지](https://expo.dev/accounts/mazimi/projects/majimi/builds/4121420a-e794-4c10-91fd-d8231c5e5f98)에서 Install 또는 APK 다운로드 선택 |
| 브라우저에서 앱 사용 | [마지미 모바일 웹](https://app.168.138.36.235.sslip.io/) |
| 팀 화면 점검과 수정 | 팀 안에서 전달받은 초대 링크로 열기 · [검사와 수정 방법](../tools/team-qa/README.md) |
| 스토어 이미지 | [아이폰](design/store/ko-KR/아이폰_한눈에.png) · [안드로이드](design/store/ko-KR/안드로이드_한눈에.png) · [스토어 준비 현황](mazimi-testing-and-store-readiness-20260927.md) |

팀 페이지에서 ‘검색할 때 필터가 사라지는지 봐 줘’처럼 적으면 예시 데이터로 화면을 확인합니다. 확인할 단계의 화면을 누르면 확대됩니다. **이 화면 수정**에서 바꾸고 싶은 점을 적고 개인 PC의 수정 도구로 이어갈 수 있습니다. 재검사 결과와 변경된 코드를 확인하고 검토 요청을 보내면 새 브랜치와 초안 PR이 생깁니다. 팀의 초대 링크는 공개 저장소에 올리지 마세요.

두 팀 배포본의 앱 소스는 [ad4a4b2](https://github.com/woominsung1116/mazimi-app/commit/ad4a4b2)입니다. Android 1.0.1(15) 파일은 95,206,599바이트입니다. SHA-256 값은 `459cde5bed10292152c94bc1994f210448feb33a815d082eab9715d0978dcc74`입니다. 서명과 패키지가 이전 버전과 일치해 업데이트 설치가 가능합니다. 기존 앱을 삭제하면 기기 내 서류와 암호화 키가 사라질 수 있습니다.

빌드 기록의 설치 파일과 GitHub 최신 코드는 별도로 관리됩니다. 로그인, 알림, 서류 공유는 실제 기기에서도 확인해 주세요. 지난 점검 결과는 [2026년 10월 2일 보고서](audits/overall-product-20261002.md)에 남아 있습니다.

## 설치해서 테스트하기

1. Android 기기에서 빌드 15 설치 페이지를 열고 APK를 내려받습니다.
2. 다운로드한 APK를 열어 설치합니다. Android에서 해당 브라우저나 파일 앱의 설치 허용을 요청하면 그 앱에 한해 허용합니다.
3. 설치된 **마지미**를 실행합니다. Expo Go나 별도의 개발 서버는 필요하지 않습니다. [Expo APK 설치 안내](https://docs.expo.dev/build-reference/apk/#physical-device)
4. 아래 순서로 기능을 확인하고 결과를 기록합니다.

| 확인할 기능 | 확인 내용 |
| --- | --- |
| 첫 실행 | 원본 초록 시작 화면·흰 로고, 로그인 화면 진입, 글꼴·이미지 표시와 재실행 |
| 로그인 | 카카오 인증 후 앱 복귀, 새 계정의 약관 동의, 동의 화면에서 앱을 껐다 켰을 때 다시 동의 화면, 새 계정으로 동의 화면을 뒤로 나가면 계정이 삭제돼 다음 로그인이 다시 새 계정으로 시작하는지, 로그인 유지와 로그아웃 |
| 온보딩 | 지역·학교·학적 선택 및 저장, 학교 미선택 시 대학 혜택 노출 여부 |
| 혜택 탐색 | 부산 금정구 선택 시 금정구와 부산 전역 공고가 보이고 다른 구 전용 공고는 빠지는지 확인 |
| 검색과 설문 | 검색 중 필터가 숨겨지고 닫으면 복원되는지, 팀 테스트에서 설문이 한 번만 제출되는지 확인 |
| 브랜드 | 즐겨찾기와 해제, 브랜드별 목록 확인 |
| 신청 준비 | 신청 방법 표시, 공식 신청처 열기, 준비 자료·체크 목록·신청 이력 |
| 서류 기능 | 개인정보가 없는 샘플 파일로 선택·보관·공유 동작 |

팀 설치용 APK와 TestFlight는 운영 API를 사용합니다. 실제 기관에 시험 신청서를 보내지 마세요. 비서 탭에서 신청처를 열고 진행 화면을 접거나 확대해도 같은 화면이 유지되는지 확인해 주세요. 공식 신청처에서 최종 제출은 사용자가 직접 합니다.

## 코드를 받아 이어서 개발하기

준비물은 Git, Node.js **20.19.4 이상**, 저장소 접근 권한입니다. Expo 재빌드는 `mazimi` 조직의 Developer 이상 권한이 있는 본인 계정을 사용합니다. [Expo 역할 안내](https://docs.expo.dev/accounts/account-types/#manage-access)

처음 설치할 때 다음 명령을 실행합니다.

```sh
git clone https://github.com/woominsung1116/mazimi-app.git
cd mazimi-app
```

기존 작업 폴더가 있다면 저장소 루트에서 `git pull --ff-only`로 최신 코드를 받습니다. 이어서 모바일 앱 의존성을 설치합니다.

```sh
cd apps/mobile
npm ci
```

로컬 웹 개발은 `.env.example`을 `.env.local`로 복사한 다음 `npm run web`으로 실행합니다. Windows PowerShell에서는 `Copy-Item .env.example .env.local`, macOS/Linux에서는 `cp .env.example .env.local`을 사용합니다. 이미 자신의 환경 설정이 있다면 파일 내용을 확인해 필요한 값을 맞춥니다.

수정한 코드와 필요한 설정을 GitHub에 커밋·push하면 다른 팀원도 그 지점부터 이어서 작업할 수 있습니다. 모바일 앱을 재빌드할 때 운영 비밀키나 서명 키를 전달할 필요는 없습니다. Android 서명 키는 Expo에서 관리합니다.

## 새 Android APK 빌드하기

`apps/mobile` 디렉터리에서 실행합니다.

```sh
npx eas-cli@latest login
npx eas-cli@latest project:info
npx eas-cli@latest build --platform android --profile preview
```

프로젝트 확인 결과는 **`@mazimi/majimi`**여야 합니다. 실제 Expo 프로젝트 slug는 `majimi`이며, 표시 이름은 마지미입니다. 프로젝트 ID는 `225a8c33-91f4-4993-beb6-1114b74b58fa`, Android 패키지는 `kr.mazimi.app`입니다. 기존 EAS 관리 Android 서명 키를 사용합니다.

`preview` 프로필은 Android versionCode를 자동 증가시키며 APK 형식과 운영 API 주소를 지정합니다. 또한 로컬 `.env.local`의 API 주소를 빌드에 사용하지 않도록 설정돼 있습니다. 빌드가 성공하면 CLI 출력 또는 Expo 빌드 상세에서 APK를 받습니다. 기존 `npm run build:preview` 명령은 iOS도 함께 요청하므로 Android 테스트에는 위 명령을 사용합니다.

새 테스트 빌드를 공유할 때는 이 문서의 APK 링크·빌드 기록·버전·소스 커밋을 함께 갱신합니다. APK 원본은 Expo에서 배포하고 Git 저장소에는 안내와 검증 결과를 남깁니다.

## 테스트 결과 전달하기

[GitHub Issues](https://github.com/woominsung1116/mazimi-app/issues)에 아래 내용을 남기면 재현하기 쉽습니다.

```text
기기 / Android 버전:
APK 빌드 링크 또는 소스 커밋:
재현 순서:
기대한 결과:
실제 결과:
발생 빈도:
```

스크린샷이나 로그에는 로그인 토큰·개인 서류·타인의 개인정보가 들어가지 않도록 확인합니다. 빌드 성공은 실기기 기능 검증 완료를 뜻하지 않으므로 위 테스트 결과를 별도로 기록합니다.
