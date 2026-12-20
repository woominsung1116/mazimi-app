# 마지미 1.0.1 한국어 스토어 이미지

[아이폰 한눈에 보기](아이폰_한눈에.png) · [안드로이드 한눈에 보기](안드로이드_한눈에.png) · [한국어 등록 문안](스토어_등록문안.md)

iPhone은 App Store Connect에 등록돼 있던 6.1형 팀 이미지 7장을 사용합니다. 브랜드 소개, 홈, 탐색, 맞춤 추천, 저장 및 알림, 신청 도우미, AI 비서 순서입니다. 6.5형과 6.9형도 같은 순서로 맞췄습니다.

Android는 [팁스터의 스토어 스크린샷 글](https://maily.so/tipster/posts/6g0zmdq9zql)을 참고해 흰 배경에 핵심 단어를 강조한 6장을 사용합니다.

| 업로드 위치 | 파일 | 크기 |
| --- | --- | --- |
| App Store iPhone 6.9형 | [7장](iPhone_6.9/) | 1320 × 2868 |
| App Store iPhone 6.5형 | [7장](iPhone_6.5/) | 1284 × 2778 |
| App Store iPhone 6.1형 | [7장](iPhone_6.1/) | 1206 × 2622 |
| Google Play 휴대전화 | [6장](Android/) | 1080 × 1920 |
| Google Play 앱 아이콘 | [PNG](Google_Play/앱_아이콘.png) | 512 × 512 |
| Google Play 그래픽 이미지 | [PNG](Google_Play/그래픽_이미지.png) | 1024 × 500 |

[캡처 원본](원본/)에는 Android 제작용 가상 기기 화면과 보관용 iOS 테스트 화면이 있습니다. Android에 들어간 일러스트의 [생성 문구](원본/imagegen-prompt.txt)와 [원본 시트](원본/마지미_일러스트.png)도 보관합니다. 플랫폼별 폴더의 번호가 붙은 파일만 스크린샷으로 등록합니다.

## 다시 만들기

저장소 루트에서 실행합니다. 같은 글꼴 굵기로 만들려면 `STORE_FONT`에 Pretendard ExtraBold OTF 파일 경로를 지정하세요. macOS 사용자 글꼴 디렉터리에 설치된 경우 자동 인식하며, 없으면 앱의 Pretendard Bold를 사용합니다.

```sh
npm ci --prefix tools/design
(cd tools/design && npx playwright install chromium)
node tools/design/render-store.mjs docs/design/store/ko-KR/원본 releases/store-ko-KR
```

스크립트가 세 iPhone 폴더에서 파일 순서, 수량, 크기와 알파 채널을 확인하고 등록본을 그대로 복사합니다. Android 화면은 외부 요청을 차단한 채 글꼴과 제목 배치를 확인하며 만듭니다. 새 폴더에 iPhone 21장, Android 6장, Google Play 이미지 2장과 플랫폼별 미리보기 2장을 출력합니다.

[Apple 화면 규격](https://developer.apple.com/help/app-store-connect/reference/app-information/screenshot-specifications/) · [Google Play 이미지 안내](https://support.google.com/googleplay/android-developer/answer/9866151?hl=ko)
