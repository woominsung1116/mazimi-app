# 마지미 1.0.1 한국어 스토어 이미지

[아이폰 한눈에 보기](아이폰_한눈에.png) · [안드로이드 한눈에 보기](안드로이드_한눈에.png) · [한국어 등록 문안](스토어_등록문안.md)

첫 두 장은 맞춤 혜택과 비서가 어떻게 쓰이는지 보여 줍니다. 지역, 조건별 대안, 마감 알림, 서류 보관함 순으로 이어집니다. [팁스터의 스토어 스크린샷 글](https://maily.so/tipster/posts/6g0zmdq9zql)을 참고했습니다. 흰 배경에 짧은 제목을 두고 한 가지 핵심 단어에만 색을 넣었습니다.

| 업로드 위치 | 파일 | 크기 |
| --- | --- | --- |
| App Store iPhone 6.9형 | [6장](iPhone_6.9/) | 1320 × 2868 |
| App Store iPhone 6.5형 | [6장](iPhone_6.5/) | 1284 × 2778 |
| Google Play 휴대전화 | [6장](Android/) | 1080 × 1920 |
| Google Play 앱 아이콘 | [PNG](Google_Play/앱_아이콘.png) | 512 × 512 |
| Google Play 그래픽 이미지 | [PNG](Google_Play/그래픽_이미지.png) | 1024 × 500 |

앱 화면은 별도 테스트 빌드에서 예시 데이터로 촬영했습니다. iOS 시뮬레이터와 Android 가상 기기의 [캡처 원본](원본/)을 플랫폼별로 사용했습니다. 작은 일러스트 여섯 개에만 내장 ImageGen을 사용했습니다. [생성 문구](원본/imagegen-prompt.txt)와 [원본 시트](원본/마지미_일러스트.png)도 함께 보관합니다. 미리보기와 원본은 업로드하지 않습니다.

## 다시 만들기

저장소 루트에서 실행합니다. 같은 글꼴 굵기로 만들려면 `STORE_FONT`에 Pretendard ExtraBold OTF 파일 경로를 지정하세요. macOS 사용자 글꼴 디렉터리에 설치된 경우 자동 인식하며, 없으면 앱의 Pretendard Bold를 사용합니다.

```sh
npm ci --prefix tools/design
(cd tools/design && npx playwright install chromium)
node tools/design/render-store.mjs docs/design/store/ko-KR/원본 releases/store-ko-KR
```

스크립트는 외부 요청을 차단하고 글꼴 로드, 제목과 아이콘 겹침, PNG 크기, 색공간, 알파 채널을 확인합니다. 결과물은 크기별 스크린샷 18장, Google Play 이미지 2장과 비교용 미리보기 2장입니다.

[Apple 화면 규격](https://developer.apple.com/help/app-store-connect/reference/app-information/screenshot-specifications/) · [Google Play 이미지 안내](https://support.google.com/googleplay/android-developer/answer/9866151?hl=ko)
