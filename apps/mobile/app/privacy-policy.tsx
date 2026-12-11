import { BulletRow, ScreenHeader } from "@/components/FigmaUI";
import React from "react";
import {
  View,
  ScrollView,
  TouchableOpacity,
  StyleSheet,
} from "react-native";
import Text from "@/components/Text";
import { useRouter } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import {
  colors,
  typography,
  spacing,
  borderRadius,
  layout,
  shadows,
} from "@/constants/theme";
import { ASSISTANT_12_MONTH_RETENTION_FROM, OPERATOR, PRIVACY_POLICY, dottedDate, koreanDate, legalRows, privacyPolicyPending } from "@/constants/legal";
import { AI_TRAINING_SETTING_PLACE, TRAINING_FILE_PLACE, TRAINING_FILE_REMOVAL } from "@/lib/aiTrainingConsent";

export default function PrivacyPolicyScreen() {
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const effective = koreanDate(PRIVACY_POLICY.effective);
  const twelveMonthsFrom = koreanDate(ASSISTANT_12_MONTH_RETENTION_FROM);

  return (
    <View style={styles.container}>
      <ScreenHeader title="개인정보처리방침" back />

      <ScrollView
        style={styles.scroll}
        contentContainerStyle={[
          styles.content,
          { paddingBottom: Math.max(insets.bottom, spacing[8]) + spacing[4] },
        ]}
        showsVerticalScrollIndicator={false}
      >
        <Text style={styles.effectiveDate}>시행일: {effective}</Text>

        {privacyPolicyPending() && (
          <Section title="변경 안내">
            <Para>
              이 방침은 {effective}부터 시행하고, AI 비서 대화 기록 보관 기간은 {twelveMonthsFrom}부터
              바뀝니다. 바뀌는 내용은 다음과 같습니다(적용일: 변경 전 → 변경 후).
            </Para>
            <BulletList
              items={[
                `앱 이용 기록(제2조, 제3조, ${effective}부터): 수집하지 않음 → 회원 번호 대신 무작위 번호로 수집, 36개월 보관(근거: 정당한 이익)`,
                `AI 비서 대화 학습(제2조, 제9조, ${effective}부터): 없음 → 동의한 회원의 동의 뒤 대화만 AI 비서 모델 학습과 답변 품질 점검, 오류 분석에 사용, ${AI_TRAINING_SETTING_PLACE}에서 철회`,
                `AI 비서 대화 기록 보관(제3조, ${twelveMonthsFrom}부터): 마지막 활동 후 30일 → 마지막 활동 후 12개월(${twelveMonthsFrom} 전에 시작한 대화는 30일)`,
                `대화의 평가 이용(제9조, ${effective}부터): 모든 회원의 대화를 품질 점검과 평가 자료에 이용 → 학습에 동의한 회원의 동의 뒤 대화만 답변 품질 점검과 오류 분석에 이용`,
                `학습 자료 보관(제9조, ${effective}부터): AI 모델을 쓰는 동안 → ${TRAINING_FILE_PLACE}에만 만든 날부터 12개월, 철회나 탈퇴 시 그 회원의 기록 삭제`,
              ]}
            />
          </Section>
        )}

        <Text style={styles.intro}>
          마지미 운영자(이하 "운영자")는 「개인정보 보호법」에 따라 이용자의 개인정보를
          처리합니다. 이 방침은 마지미 앱과 웹(이하 "서비스")에서 어떤 개인정보를 어떤
          근거로 처리하고, 얼마나 보관하며, 이용자가 어떻게 권리를 행사할 수 있는지
          안내합니다.
        </Text>

        <Section title="제1조 처리 목적">
          <BulletList
            items={[
              "회원 식별과 로그인 유지, 부정 이용 방지",
              "회원이 입력한 조건에 맞는 정책, 장학금, 기업 혜택 추천과 조건 확인",
              "저장한 혜택, 준비 서류 체크 목록, 신청 이력 관리",
              "혜택 질문 답변과 AI 혜택 비서의 요청 처리, 회원이 승인한 변경의 실행과 기록",
              "회원이 켠 마감 알림, 공고 변경 알림, AI 비서 알림 발송",
              "오류 대응, 보안 점검, 서비스 품질 개선과 이용 통계 작성",
              "법령 준수와 분쟁 대응",
            ]}
          />
        </Section>

        <Section title="제2조 처리하는 개인정보 항목과 처리 근거">
          <Para style={styles.subHeading}>
            서비스 제공(계약 이행)에 필요해 동의 없이 처리하는 항목
          </Para>
          <Para style={styles.noteText}>
            근거: 개인정보 보호법 제15조 제1항 제4호. 아래 항목은 회원이 요청한 서비스를
            제공하는 데 필요한 만큼만 처리합니다.
          </Para>
          <BulletList
            items={[
              "가입: 카카오 또는 Google 계정 식별자나 Apple 사용자 식별자, 프로필 이름, 프로필 이미지(제공되는 경우). 카카오는 닉네임과 프로필 사진, Google은 기본 프로필(openid, profile)만 요청하고, Apple은 이름과 이메일 없이 사용자 식별자만 받으며, 이메일, 전화번호, 메일, 드라이브 권한은 요청하지 않습니다.",
              "추천 기본 조건: 닉네임, 생년월일, 거주 시도와 시군구",
              "회원이 입력한 경우의 추천 조건: 학교 종류와 학교명, 학년, 학적 상태, 취업 상태, 군 복무 상태, 소득 구간, 학자금 지원구간, 기준중위소득 구간, 가구원 수, 무주택 여부, 혼인 여부, 신혼 여부, 자녀 수, 관심 분야. 입력하지 않아도 서비스를 이용할 수 있으며, 입력하지 않은 조건은 추천에서 확인 필요로 표시됩니다.",
              "서비스 이용 기록: 저장한 혜택, 알림 설정, 준비 체크 상태, 직접 추가한 준비 서류 이름, 신청 상태와 이력, 직접 입력한 접수번호와 신청 메모(선택), 신청 당시 공고 내용과 기록 시각",
              "약관 동의 기록: 동의한 이용약관과 개인정보 처리 안내의 버전, 만 14세 이상 확인, 동의 시각",
              "대학 인증 요청 시: 학교 이름, 교육 과정(대학 또는 대학원), 요청 시각, 운영자의 확인 결과와 확인 시각. 운영자가 확인하면 프로필의 학교 종류와 학교명을 요청한 값으로 바꿉니다.",
              "AI 혜택 비서 이용 시: 가린 요청 문장, 비서가 보여 준 결과와 승인 카드 기록(제9조)",
              "알림: 푸시 알림 토큰과 기기 운영체제 종류, 알림 수신 설정, 푸시 발송 결과",
              "자동 생성 정보: 서버 기록(요청 시각, 요청 경로, 처리 결과, 오류 내용, 일부 기록의 회원 번호), 접속 IP 주소(과도한 요청을 막는 데 쓰며 서버 메모리에서만 처리하고 기록하지 않음. 운영진의 관리 기능 접속 기록은 제12조)",
            ]}
          />
          <Para style={[styles.subHeading, { marginTop: spacing[3] }]}>
            운영자의 정당한 이익을 위해 처리하는 항목
          </Para>
          <Para style={styles.noteText}>
            근거: 개인정보 보호법 제15조 제1항 제6호. 추천과 화면을 회원에게 더 맞게 고치는 운영자의
            정당한 이익을 달성하는 데 필요하고, 아래처럼 최소 항목만 무작위 번호로 정해진 기간
            보관하므로 그 이익과 상당한 관련이 있고 합리적인 범위를 초과하지 아니하며, 명백하게
            정보주체의 권리보다 우선하는 경우라고 판단했습니다. 원하지 않으면 회원 탈퇴나 제14조의
            연락처로 처리 정지를 요구할 수 있습니다.
          </Para>
          <BulletList
            items={[
              "앱 이용 기록: 앱 실행, 혜택 상세 조회와 들어온 경로, 검색 결과가 있었는지와 고른 분야, 제공 기관 필터, 혜택 저장과 해제, 공식 사이트로 이동, 신청 도우미 시작과 서류 단계, 알림을 눌러 들어온 기록, 직접 기록한 신청 완료와 수혜 결과, 기록 시각. 회원 번호 대신 별도 무작위 번호로 저장합니다. 이 번호와 회원을 잇는 대응표를 운영자 서버에 함께 두므로 운영자는 기록이 어느 회원 것인지 알 수 있으며, 회원 탈퇴 시 기록과 대응표를 함께 삭제합니다. 검색어 원문, AI 비서 대화 내용, 소득과 서류 내용은 넣지 않습니다. 로그인하지 않은 이용자의 이용은 사람이나 기기를 알아볼 수 있는 정보 없이 날짜별 건수로만 셉니다.",
            ]}
          />
          <Para style={[styles.subHeading, { marginTop: spacing[3] }]}>
            동의를 받아 처리하는 항목
          </Para>
          <BulletList
            items={[
              "혜택 질문의 AI 요약(선택): 질문 화면에서 동의한 경우에만 질문 내용을 AI 모델로 처리합니다(제9조). 동의하지 않아도 공고 원문 인용과 규칙 기반 안내는 이용할 수 있습니다.",
              `AI 비서 대화 학습(선택): AI 비서를 처음 열 때나 ${AI_TRAINING_SETTING_PLACE}에서 동의한 경우에만, 동의한 뒤의 AI 비서 대화(가린 요청 문장과 처리 결과)를 AI 비서 모델 학습과 답변 품질 점검, 오류 분석에만 씁니다(근거: 개인정보 보호법 제15조 제1항 제1호, 보관은 제9조). 동의하지 않아도 AI 비서의 모든 기능을 이용할 수 있고, 같은 설정에서 언제든 철회할 수 있습니다.`,
            ]}
          />
          <Para style={[styles.subHeading, { marginTop: spacing[3] }]}>
            운영자가 수집하지 않는 정보
          </Para>
          <BulletList
            items={[
              "서류 보관함의 파일과 서류 작성 도우미에 입력한 내용은 이용자 기기 안에서만 처리하며 운영자 서버로 보내지 않습니다(제7조, 제8조).",
              "주민등록번호, 계좌번호, 장애 여부 등 건강 정보는 서버에 수집하지 않습니다. 이런 정보를 수집하게 되면 이 방침을 먼저 바꾸고 따로 동의를 받습니다.",
              "GPS 등 기기 위치정보는 수집하지 않습니다. 거주 지역은 이용자가 직접 고른 값만 저장합니다.",
              "광고 식별자와 외부 행동 분석 도구는 사용하지 않습니다. 앱 이용 기록은 운영자 서버에만 저장합니다.",
            ]}
          />
        </Section>

        <Section title="제3조 보유 기간">
          <Para>
            개인정보는 처리 목적을 달성하면 지체 없이 파기합니다. 항목별 보유 기간은
            다음과 같습니다.
          </Para>
          <BulletList
            items={[
              "계정, 프로필, 저장한 혜택, 알림 설정, 신청 기록과 접수번호, 공고 사본, 대학 인증 요청 기록, 약관 동의 기록: 회원 탈퇴 시까지",
              `AI 비서 대화 기록: 마지막 활동 후 12개월. ${twelveMonthsFrom} 전에 시작한 대화는 마지막 활동 후 30일. 기록 화면에서 언제든 바로 삭제할 수 있습니다.`,
              `AI 비서 학습 자료 파일(제9조): 만든 날부터 12개월까지 씁니다. 12개월이 지난 파일은 ${TRAINING_FILE_REMOVAL} 삭제하고, 학습 동의를 철회하거나 대화를 지우거나 회원 탈퇴하면 그 회원의 기록을 ${TRAINING_FILE_REMOVAL} 파일에서 지웁니다.`,
              "AI 비서 실행 기록(변경 종류, 결과, 시각만 남기고 요청 문장과 혜택 내용은 남기지 않음): 1년. 회원 탈퇴 시 계정과의 연결을 끊습니다.",
              "서버 기록: 서버 프로그램마다 최근 50MB 분량만 남기고 오래된 기록부터 자동 삭제",
              "푸시 발송 결과(알림 토큰, 발송 상태): 발송 확인과 장애 대응을 위해 발송 후 30일 보관합니다. 회원 탈퇴 시 바로 삭제합니다.",
              "앱 이용 기록: 기록 후 36개월이 지나면 삭제하고, 회원 탈퇴 시 바로 삭제합니다. 회원을 알아볼 수 없는 날짜별 집계 건수는 기간 없이 보관합니다. 운영진 관리 화면에는 집계 숫자만 보여 주며, 1~4는 '5 미만'으로 가리고 그 밖의 숫자는 5 단위로 반올림해 보여 줍니다.",
              "복구용 백업: 일반 조회에 쓰지 않으며, 7일이 지난 백업은 다음 날 백업 때 삭제하므로 최대 8일 남습니다. 삭제 직전에 만든 백업에는 그 기간 동안 기록이 남을 수 있습니다.",
              "법령에 따라 따로 보관해야 하는 정보가 있으면 그 근거와 기간을 이 방침에 적습니다.",
            ]}
          />
        </Section>

        <Section title="제4조 파기 절차와 방법">
          <BulletList
            items={[
              "보유 기간이 끝나거나 처리 목적을 달성한 정보는 지체 없이 파기합니다.",
              "소셜 로그인으로 새로 만든 계정이 필수 약관에 동의하지 않고 동의 화면을 나가면 그 계정과 가입 정보를 바로 삭제합니다. 동의 화면에서 앱을 닫아 동의하지 않은 계정은 가입 후 7일이 지나면 삭제합니다.",
              "전자 파일은 복구할 수 없는 방법으로 삭제합니다. 종이 문서로 보관하는 개인정보는 없습니다.",
            ]}
          />
        </Section>

        <Section title="제5조 제3자 제공">
          <Para>
            운영자는 이용자의 개인정보를 제3자에게 제공하지 않습니다. 다만 법률에 특별한
            규정이 있거나 법령상 의무를 지키기 위해 불가피한 경우에는 법령이 정한 범위에서
            제공할 수 있습니다.
          </Para>
          <Para style={styles.noteText}>
            카카오, Google, Apple 로그인은 이용자가 고른 계정으로 본인을 확인하는 것이며,
            운영자는 로그인에 필요한 정보만 받습니다. Apple로 가입한 회원이 탈퇴하면 Apple에
            마지미 로그인 연결 해제를 요청합니다. 공식 신청처 링크를 누르면 해당 기관 사이트로
            이동하고, 그 사이트의 개인정보 처리에는 해당 기관의 방침이 적용됩니다.
          </Para>
        </Section>

        <Section title="제6조 처리 위탁과 국외 이전">
          <Para>
            운영자는 서비스 운영을 위해 아래 업체에 개인정보 처리를 맡깁니다. 각 업체와의
            이용 계약(데이터 처리 약관)에는 목적 외 처리 금지, 안전성 확보조치, 재위탁 관리가
            들어 있습니다.
          </Para>
          <BulletList
            items={[
              "Oracle Corporation(Oracle Cloud Infrastructure): API 서버, 수집 작업, AI 모델 운영",
              "Supabase, Inc.(재수탁: Amazon Web Services): 계정, 프로필, 신청 기록 데이터베이스 운영(서버 위치 대한민국 서울)",
              "650 Industries, Inc.(Expo): 푸시 알림 전송 중계, 앱 업데이트 배포",
              "Google LLC(Firebase Cloud Messaging), Apple Inc.(Apple Push Notification service): 기기로 푸시 알림 전달",
            ]}
          />
          <Para style={[styles.subHeading, { marginTop: spacing[3] }]}>국외 이전</Para>
          <Para>
            서비스 제공 계약을 이행하기 위해 아래와 같이 개인정보를 국외에서 처리하며,
            개인정보 보호법 제28조의8 제1항 제3호 가목에 따라 이 방침으로 알립니다.
          </Para>
          <BulletList
            items={[
              "Oracle Corporation / 일본(오사카 리전) / API 요청 처리, AI 모델 처리, 데이터베이스 복구용 백업 보관 / 제2조의 항목, 가린 AI 요청 문장 / 서비스 이용 시와 매일 백업 시 네트워크로 전송 / 서버 기록과 백업은 제3조의 기간 동안 보관 / 연락처: Oracle 개인정보 문의 웹 양식(oracle.com/legal/privacy)",
              "650 Industries, Inc. / 미국 / 푸시 알림 중계와 앱 업데이트 배포 / 푸시 알림 토큰, 알림 제목과 내용(요청 내용과 개인 조건은 넣지 않음), 업데이트 확인 시 기기 접속 정보(IP 주소, 앱 버전, 운영체제) / 알림을 보낼 때와 앱이 업데이트를 확인할 때 네트워크로 전송 / 전달 처리에 필요한 기간(Expo 개인정보 처리방침에 따름) / 연락처: privacy@expo.dev",
              "Google LLC, Apple Inc. / 미국 / 기기로 푸시 알림 전달 / 푸시 알림 토큰, 알림 내용 / 알림을 보낼 때 네트워크로 전송 / 전달 처리에 필요한 기간(각 사 개인정보 처리방침에 따름) / 연락처: Google 개인정보 문의 양식(support.google.com/policies), Apple 개인정보 문의 양식(apple.com/legal/privacy/contact)",
            ]}
          />
          <Para style={styles.noteText}>
            국외 이전을 원하지 않으면 회원 탈퇴로 처리를 멈출 수 있습니다. 푸시 알림 관련
            이전은 앱 알림 설정이나 기기 설정에서 알림을 끄면 멈추며, 이 경우 푸시 알림을
            받을 수 없습니다. API 서버 처리는 서비스 제공에 필요하므로 이를 거부하면 회원
            서비스를 이용할 수 없습니다.
          </Para>
        </Section>

        <Section title="제7조 서류 보관함(기기 안 처리)">
          <Para>
            서류 보관함은 이용자가 등록한 서류를 이용자 기기에만 보관하는 기능이며, 운영자는
            서류 파일과 그 내용을 수집하지 않습니다.
          </Para>
          <BulletList
            items={[
              "보관 대상: 주민등록등본과 초본, 가족관계증명서, 소득증명원, 재학, 휴학, 졸업증명서, 건강보험료 납부확인서와 자격득실확인서, 통장 사본, 장애인증명서 등 이용자가 직접 등록하는 파일과 서류 이름, 종류, 발급일, 유효기간",
              "용도: 준비 서류 체크 목록과 보관 서류 이름 비교, 발급일 기준 갱신 시점 안내",
              "유효기간 알림: 이용자가 등록한 유효기간 7일 전과 마지막 날에 기기 알림을 보냅니다. 알림은 이 기기에서만 예약하고, 알림에는 서류 종류와 남은 날짜만 담습니다. 장애인증명서와 건강보험 서류는 종류도 표시하지 않습니다.",
              "서류 준비 알림: 마감 알림을 켠 관심 혜택의 마감 7일 전과 3일 전, 공고가 요구하는 서류가 이 기기 보관함에 없거나 발급 기한이 지났으면 기기 알림을 보냅니다. 서류 비교는 기기 안에서만 하고, 같은 날의 알림은 하나로 합칩니다.",
              "보기: 보관함에서 서류를 열면 앱 안에서 보여 주고, 보는 동안 화면 캡처를 막습니다. PDF는 앱에 들어 있는 PDF 표시 프로그램(pdf.js)으로 기기 안에서 그리며, 이때 네트워크를 쓰지 않습니다. 비밀번호가 걸린 PDF는 비밀번호를 물어보고, 입력한 비밀번호는 그 화면에서만 쓰며 저장하지 않습니다.",
              "안전조치: 계정별 기기 보관 키로 AES-256 암호화하고 무결성을 확인합니다. 앱이 만든 임시 평문 사본은 처리 후 삭제하며, 이용자가 원래 갖고 있던 파일은 바꾸지 않습니다. 웹에서는 파일 보관 기능을 제공하지 않습니다.",
              "건강 상태를 알 수 있는 서류(건강보험 서류, 장애인증명서)는 다른 서류와 따로 동의를 받은 뒤에 보관할 수 있으며, 보관함에서 지우거나 탈퇴할 때까지 보관합니다. 동의하지 않아도 다른 서류 보관 기능은 그대로 이용할 수 있습니다.",
              "삭제: 이용자가 보관함에서 지우면 바로 삭제되고, 회원 탈퇴나 앱 삭제 시 이 기기의 보관 서류도 삭제됩니다. 유효기간이 지나거나 발급 후 90일이 지난 서류는 확인 필요로 표시만 하며 자동으로 지우지 않습니다.",
              "백업: 서류 파일과 암호화 키는 기기 백업에 포함되지 않습니다. 서류 이름, 종류, 날짜 목록은 기기 백업에 포함될 수 있어서, 다른 기기로 옮기면 파일 없이 목록만 복원됩니다.",
              "공유: 앱이 서류를 자동으로 외부에 보내지 않습니다. 이용자가 공유나 내보내기를 고르면 고른 앱이나 저장 위치로 파일을 전달합니다.",
              "운영자가 보관하지 않으므로 기기를 잃어버리거나 초기화하면 복구할 수 없습니다.",
            ]}
          />
        </Section>

        <Section title="제8조 서류 작성 도우미(기기 안 양식 작성)">
          <Para>
            서류 작성 도우미는 기관이 공개한 빈 양식에 이용자가 입력하고 확인한 내용을
            이용자 기기 안에서 옮겨 적는 무료 본인 작성 보조 기능입니다. 운영자는 신청서를
            대신 작성하거나 기관에 제출하지 않으며, 금융상품 신청서는 지원하지 않습니다.
          </Para>
          <BulletList
            items={[
              "기기 안에서 처리하는 항목: 성명, 생년월일, 연락처, 주소, 이메일, 학교와 학과, 학년, 학번, 은행명과 예금주, 주민등록번호, 계좌번호, 손으로 그린 서명, 이름 도장 이미지 등 양식이 요구하는 항목",
              "제안값: 프로필의 학교명과 학년, 오늘 날짜, 이용자가 켠 경우 기기에 기억한 성명, 연락처, 주소, 이메일. 제안값은 이용자가 확인하거나 고쳐야 양식에 반영됩니다.",
              "입력 내용과 작성한 신청서 파일은 운영자 서버로 보내지 않습니다. 빈 양식은 기관이 공개한 주소에서 기기가 직접 받으며, 운영자가 확인한 원본과 크기나 해시가 다르면 쓰지 않습니다. 운영자 서버에는 양식의 입력 칸 위치만 있습니다.",
              "미리보기는 앱에 들어 있는 PDF 표시 프로그램(pdf.js)으로 기기 안에서 그리며, 이때 네트워크를 쓰지 않습니다.",
              "주민등록번호와 계좌번호는 작성하는 동안 앱 메모리에서만 쓰고 기기나 서버에 저장하지 않습니다. 작성본을 내보내거나 작성 화면을 나가면 지우며, 기억하기와 제안값 대상이 아닙니다.",
              "기억하기(선택): 이용자가 켠 경우에만 성명, 연락처, 주소, 이메일을 기기 보안 저장소(iOS Keychain, Android Keystore)에 암호화해 저장합니다. 작성 화면의 기억한 정보 지우기나 회원 탈퇴로 삭제됩니다.",
              "작성 기록: 작성 일시, 사업명, 양식 이름과 버전(해시)만 기기에 남기며 입력 내용은 남기지 않습니다. 회원 탈퇴 시 삭제됩니다.",
              "작성본 파일은 이용자가 고른 저장 위치나 앱으로만 전달되고, 앱이 만든 임시 사본은 전달 직후 삭제합니다.",
            ]}
          />
        </Section>

        <Section title="제9조 AI 기능의 개인정보 처리">
          <Para>
            혜택 질문의 AI 요약과 AI 혜택 비서는 기본적으로 꺼져 있고, 운영자가 제공을
            시작한 경우에만 앱에 보입니다. AI 모델은 운영자가 제6조의 서버에서 직접 운영하는
            비공개 모델이며, 외부 AI 서비스로 개인정보를 보내지 않습니다.
          </Para>
          <Para style={styles.subHeading}>혜택 질문</Para>
          <BulletList
            items={[
              "질문은 답변을 만드는 데만 쓰고 대화 기록으로 저장하지 않습니다.",
              "AI 요약에 동의한 질문만 AI 모델로 처리합니다. 모델에 보내는 것은 질문 내용과 서버가 찾은 공고 원문 문장뿐이며, 프로필, 보관 서류, 계정 정보는 보내지 않습니다.",
              "질문의 이메일, 링크, 긴 숫자는 보내기 전에 가립니다. 모든 형태의 개인정보를 찾아내지는 못하므로 질문에 개인정보를 적지 말아 주세요.",
            ]}
          />
          <Para style={[styles.subHeading, { marginTop: spacing[3] }]}>AI 혜택 비서</Para>
          <BulletList
            items={[
              "요청 문장: 이메일 주소, 링크, 여섯 자리 이상 이어진 숫자(전화번호, 주민등록번호, 계좌번호 등), 아이디, 비밀번호, 인증번호 뒤의 값을 가린 뒤 최대 300자를 대화 기록으로 저장하고, 제3조의 기간 동안 보관합니다. 모든 형태의 개인정보를 찾아내지는 못하므로 주민등록번호, 연락처, 계좌번호는 적지 말아 주세요.",
              "처리 결과: 비서가 보여 준 혜택 목록, 조건 확인 결과, 준비 항목, 공고 인용, 승인 카드 내용과 처리 결과를 대화 기록에 저장합니다.",
              "프로필 수정 카드로 바꿀 수 있는 항목은 거주 지역, 학적 상태, 취업 상태, 학년, 소득 구간, 학자금 지원구간, 가구원 수뿐이며, 바꿀 항목과 승인 전후 값은 대화 기록과 같은 기간 보관합니다.",
              "준비 서류와 서류 보관함의 비교, 서식 작성 도우미의 초안 작성은 기기 안에서만 합니다. 보관 서류 정보와 서식 입력값은 서버나 AI 모델로 보내지 않습니다.",
              "자주 쓰는 요청은 AI 모델 없이 규칙으로 처리합니다. 규칙으로 처리하지 못한 요청은 가린 요청 문장과 보고 있던 혜택이 있는지, 고른 혜택이 몇 개인지만 AI 모델에 보내 처리 순서를 정합니다. 프로필, 혜택 원문, 서류, 계정 정보, 이전 대화는 보내지 않습니다.",
              "조건 충족 여부와 금액, 기간은 AI 모델이 아니라 저장된 공고 정보와 규칙으로 정합니다.",
              "처리가 오래 걸린 요청은 끝났을 때 푸시로 알리며, 알림에는 요청 내용을 넣지 않습니다. 주간 할 일 브리핑, 저장한 혜택의 공고 변경, 멈춘 준비 알림은 이용자가 켠 항목만, 푸시를 허용한 경우 오전 9시부터 오후 9시 사이에 하루 최대 1건 보냅니다. 공고 변경 알림을 켜면 저장한 혜택의 마감, 조건, 서류, 금액 비교값을 보관하고, 끄면 삭제합니다.",
            ]}
          />
          <Para style={[styles.subHeading, { marginTop: spacing[3] }]}>
            AI 모델 학습과 부적절한 답변 신고
          </Para>
          <BulletList
            items={[
              `AI 비서 대화는 AI 비서 대화 학습에 동의한 회원의, 동의한 뒤의 대화만, AI 비서 모델 학습과 답변 품질 점검, 오류 분석에만 씁니다(제2조). 동의하지 않은 회원의 대화는 학습, 평가, 오류 분석 등 어떤 자료로도 내보내지 않으며, 동의는 ${AI_TRAINING_SETTING_PLACE}에서 언제든 철회할 수 있습니다.`,
              "학습 자료로 내보낼 때는 요청 문장과 답변에서 이메일 주소, 링크, 여섯 자리 이상 이어진 숫자(전화번호, 주민등록번호, 계좌번호 등), 아이디, 비밀번호, 인증번호 뒤의 값을 가리고, 회원 번호를 내보낼 때마다 다른 임의 번호로 바꿉니다. 학습 자료는 외부에 제공하지 않습니다.",
              `학습 자료 파일은 운영자가 관리하며 ${TRAINING_FILE_PLACE}에만 보관하고, 운영 서버에 남기거나 다른 곳에 복사하지 않습니다. 학습 동의를 철회하거나 대화를 지우거나 회원 탈퇴하면 그 회원의 기록을 ${TRAINING_FILE_REMOVAL} 파일에서 지우고 이후 자료에서 빼며, 만든 날부터 12개월이 지난 파일은 ${TRAINING_FILE_REMOVAL} 삭제합니다.`,
              "이미 학습을 마친 AI 모델에서는 반영된 내용을 지우지 못할 수 있습니다.",
              "AI 비서의 답변이 틀리거나 부적절하면 제14조의 연락처로 알려 주세요. 확인한 뒤 고치거나 이의에 대한 결과를 알립니다.",
            ]}
          />
        </Section>

        <Section title="제10조 추천과 자동화된 결정">
          <BulletList
            items={[
              "추천과 조건 확인은 이용자가 입력한 조건(생년월일, 거주 지역, 학적, 취업 상태, 소득 구간 등)과 공고에 적힌 지원 조건을 운영자가 정한 규칙으로 비교해 맞을 가능성과 확인이 필요한 조건을 보여 주는 기능입니다.",
              "추천 결과는 혜택을 찾는 데 쓰는 참고 정보이며, 지원 자격과 선정은 각 제공기관이 정합니다. 따라서 이용자의 권리나 의무에 중대한 영향을 미치는 자동화된 결정(개인정보 보호법 제37조의2)에 해당하지 않습니다.",
              "추천 이유가 궁금하면 혜택 상세 화면에서 맞는 조건과 확인이 필요한 조건을 볼 수 있고, 제14조의 연락처로 설명을 요청할 수 있습니다.",
            ]}
          />
        </Section>

        <Section title="제11조 정보주체의 권리와 행사 방법">
          <Para>
            이용자는 언제든 자신의 개인정보 열람, 정정, 삭제, 처리 정지를 요구하고 동의를
            철회할 수 있습니다.
          </Para>
          <BulletList
            items={[
              `앱에서 직접: 내 정보 편집에서 프로필 확인과 정정, 알림 설정에서 알림 끄기, AI 비서 기록 화면에서 대화 삭제, ${AI_TRAINING_SETTING_PLACE} 끄기, 내 정보 화면에서 회원 탈퇴`,
              "그 밖의 요구: 제14조의 연락처로 요청하면 본인 확인 후 10일 안에 처리하고 결과를 알립니다. 법령에 따라 거절하거나 미뤄야 하면 그 이유를 알립니다.",
              "대리인: 법정대리인이나 위임을 받은 사람도 위임장을 내고 요구할 수 있습니다.",
              "서비스는 만 14세 이상만 가입할 수 있으며, 만 14세 미만 아동의 개인정보는 알면서 수집하지 않습니다. 만 14세 미만으로 확인된 계정은 삭제합니다.",
            ]}
          />
        </Section>

        <Section title="제12조 안전성 확보조치">
          <BulletList
            items={[
              "관리 조치: 개인정보를 다루는 사람을 운영진으로 한정하고 권한을 최소로 부여합니다.",
              "기술 조치: 전송 구간 HTTPS(TLS 1.2 이상) 암호화, 데이터베이스 접근 통제와 행 단위 접근 제한, 운영 비밀키 분리 보관, 코드를 바꿀 때마다 서버 의존성 취약점 자동 점검",
              "기기 안 보호: 로그인 토큰은 기기 보안 저장소(iOS Keychain, Android Keystore)에 보관하고, 서류 보관함 파일은 기기 안에서 AES-256으로 암호화합니다. 운영자 서버는 평문 서류를 받지 않습니다.",
              "운영 서버와 데이터베이스 접속은 운영진의 개인 키와 계정으로 한정합니다.",
              "접속 기록: 운영진이 관리 기능을 쓸 때마다 계정, 시각, 접속 IP 주소, 요청 경로와 처리 결과를 기록하고 1년 동안 보관한 뒤 삭제합니다.",
            ]}
          />
        </Section>

        <Section title="제13조 자동 수집 장치와 기기 접근 권한">
          <Para>
            필수 약관 동의 기록은 서버에, 앱 설정과 민감정보 서류 동의 상태, 이 기기에서 약관 동의를 확인한 회원 번호는 기기나 브라우저의 로컬 저장소에 보관합니다. 웹 앱의 로그인
            토큰은 브라우저 세션 저장소에 보관하며, 웹 회원 로그인과 관리자 웹 로그인에는
            로그인 유지용 쿠키를 씁니다. 앱 이용 기록(제2조)은 서버로 보내기 전까지 기기나 브라우저 저장소에 최대 7일 보관하며, 로그아웃하거나 탈퇴하면 그 회원의 보내지 않은 기록을 지웁니다. 광고를 위한 쿠키와 외부 추적 도구는 쓰지 않습니다. 로그아웃하거나
            브라우저 설정에서 저장소를 지우면 관련 정보가 삭제되며, 이 경우 다시 로그인해야
            합니다.
          </Para>
          <Para>
            앱은 아래 기기 권한을 기능을 쓸 때만 요청하며, 모두 선택 권한입니다. 허용하지
            않아도 해당 기능 외의 서비스는 이용할 수 있고, 기기 설정에서 언제든 바꿀 수
            있습니다.
          </Para>
          <BulletList
            items={[
              "알림: 마감 알림과 AI 비서 알림 받기",
              "카메라: 서류 보관함에 서류 사진 찍어 넣기",
              "사진: 서류 보관함에 저장된 사진 넣기",
              "캘린더: 신청 마감일을 기기 캘린더에 추가하기",
            ]}
          />
        </Section>

        <Section title="제14조 개인정보 보호책임자와 문의">
          <View style={styles.contactCard}>
            {legalRows([
              ["개인정보 보호책임자", OPERATOR.privacyOfficer],
              ["전화번호", OPERATOR.phone],
              ["이메일", OPERATOR.email],
            ]).map(([label, value], i, rows) => (
              <ContactRow key={label} label={label} value={value} isLast={i === rows.length - 1} />
            ))}
          </View>
          <Para>
            개인정보 처리와 관련한 문의, 불만, 피해 구제와 권리 행사는 위 연락처로 접수하며
            지체 없이 답변합니다.
          </Para>
        </Section>

        <Section title="제15조 권익침해 구제 방법">
          <Para>
            개인정보 침해에 대한 신고나 상담은 아래 기관에도 문의할 수 있습니다.
          </Para>
          <BulletList
            items={[
              "개인정보 분쟁조정위원회: 1833-6972, www.kopico.go.kr",
              "개인정보 침해신고센터: 118, privacy.kisa.or.kr",
              "대검찰청: 1301, www.spo.go.kr",
              "경찰청: 182, ecrm.police.go.kr",
            ]}
          />
        </Section>

        <Section title="제16조 처리방침의 변경">
          <BulletList
            items={[
              "이 방침을 바꾸면 시행 7일 전부터 앱 공지로 알리고, 이용자 권리에 중요한 변경은 30일 전부터 알립니다.",
              "새로 동의가 필요한 변경은 계속 이용만으로 동의한 것으로 보지 않고, 다음 로그인이나 앱 실행 때 따로 동의를 받습니다.",
            ]}
          />
          <Para style={styles.noteText}>
            개정 이력: {dottedDate(PRIVACY_POLICY.effective)}({dottedDate(PRIVACY_POLICY.announced)} 공고)
            앱 이용 기록과 그 처리 근거, AI 비서 대화 학습(선택 동의)의 항목과 동의, 철회 방법, AI
            비서 대화 기록 보관 기간(12개월, {dottedDate(ASSISTANT_12_MONTH_RETENTION_FROM)}부터), 학습
            자료 파일의 보관과 삭제, 동의한 회원의 대화만 쓰는 학습, AI 답변 신고 방법을
            반영했습니다. 2026.12.08 국외 이전, 처리 근거별 항목, 추천과 자동화된 결정, AI 비서
            기록의 품질 개선 이용, 실제 수집 항목(생년월일과 선택 조건), 푸시 전송 업체를
            반영했습니다. 2026.10.12 서류 작성 도우미의 처리 방식을 추가했습니다. 2026.10.09
            보관 서류 처리 목적과 혜택 질문 처리 방식을 실제 기능에 맞췄습니다. 2026.09.23 실제
            입력 항목, 운영 구성, 백업 보관, 서류 공유와 계정별 보관 방식을 반영했습니다.
          </Para>
        </Section>

        <Text style={styles.footer}>
          이 개인정보처리방침은 {effective}부터 시행합니다.
        </Text>
      </ScrollView>
    </View>
  );
}

// ---------------------------------------------------------------------------
// Sub-components
// ---------------------------------------------------------------------------

function Section({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <View style={styles.section}>
      <Text style={styles.sectionTitle}>{title}</Text>
      {children}
    </View>
  );
}

function Para({
  children,
  style,
}: {
  children: React.ReactNode;
  style?: object;
}) {
  return <Text style={[styles.para, style]}>{children}</Text>;
}

function BulletList({ items }: { items: string[] }) {
  return (
    <View style={styles.bulletList}>
      {items.map((item, i) => (
        <BulletRow key={i} style={styles.bulletText}>{item}</BulletRow>
      ))}
    </View>
  );
}

function ContactRow({
  label,
  value,
  isLast = false,
}: {
  label: string;
  value: string;
  isLast?: boolean;
}) {
  return (
    <View style={[styles.contactRow, !isLast && styles.contactRowDivider]}>
      <Text style={styles.contactLabel}>{label}</Text>
      <Text style={styles.contactValue}>{value}</Text>
    </View>
  );
}

// ---------------------------------------------------------------------------
// Styles
// ---------------------------------------------------------------------------

const styles = StyleSheet.create({
  container: {
    flex: 1,
    backgroundColor: colors.surfaceContainerLow,
  },

  header: {
    flexDirection: "row",
    alignItems: "center",
    backgroundColor: colors.surfaceContainerLowest,
    paddingHorizontal: layout.pagePadding,
    paddingBottom: spacing[3],
    ...shadows.header,
  },
  backButton: {
    width: layout.touchTargetMin,
    height: layout.touchTargetMin,
    alignItems: "center",
    justifyContent: "center",
    marginLeft: -spacing[2],
  },
  headerTitle: {
    flex: 1,
    textAlign: "center",
    fontSize: typography.fontSize.md, lineHeight: 24,
    fontWeight: typography.fontWeight.bold,
    color: colors.onSurface,
  },
  headerRight: {
    width: layout.touchTargetMin,
  },

  scroll: {
    flex: 1,
  },
  content: {
    paddingHorizontal: layout.pagePadding,
    paddingTop: spacing[6],
    gap: spacing[6],
  },

  effectiveDate: {
    fontSize: typography.fontSize.xs, lineHeight: 16,
    fontWeight: typography.fontWeight.regular,
    color: colors.textMuted,
    marginBottom: -spacing[2],
  },

  intro: {
    fontSize: typography.fontSize.sm,
    fontWeight: typography.fontWeight.regular,
    color: colors.textSecondary,
    lineHeight: 20,
  },

  section: {
    gap: spacing[3],
  },
  sectionTitle: {
    fontSize: typography.fontSize.base,
    fontWeight: typography.fontWeight.bold,
    color: colors.onSurface,
    lineHeight: 20,
  },

  para: {
    fontSize: typography.fontSize.sm,
    fontWeight: typography.fontWeight.regular,
    color: colors.textSecondary,
    lineHeight: 20,
  },
  subHeading: {
    fontSize: typography.fontSize.sm,
    fontWeight: typography.fontWeight.semibold,
    color: colors.onSurface,
    lineHeight: 20,
  },
  noteText: {
    fontSize: typography.fontSize.xs,
    color: colors.textMuted,
    lineHeight: 16,
    backgroundColor: colors.surfaceContainerHigh,
    padding: spacing[3],
    borderRadius: borderRadius.md,
  },

  bulletList: {
    gap: spacing[2],
  },
  bulletText: {
    flex: 1,
    fontSize: typography.fontSize.sm,
    fontWeight: typography.fontWeight.regular,
    color: colors.textSecondary,
    lineHeight: 20,
  },

  contactCard: {
    backgroundColor: colors.surfaceContainerLowest,
    borderRadius: borderRadius.lg,
    paddingHorizontal: layout.cardPadding,
    ...shadows.card,
  },
  contactRow: {
    flexDirection: "row",
    justifyContent: "space-between",
    alignItems: "center",
    paddingVertical: spacing[3],
    minHeight: layout.touchTargetMin,
  },
  contactRowDivider: {
    borderBottomWidth: 0.5,
    borderBottomColor: colors.outlineVariant,
  },
  contactLabel: {
    fontSize: typography.fontSize.sm, lineHeight: 20,
    fontWeight: typography.fontWeight.medium,
    color: colors.textSecondary,
  },
  contactValue: {
    fontSize: typography.fontSize.sm, lineHeight: 20,
    fontWeight: typography.fontWeight.semibold,
    color: colors.onSurface,
  },

  footer: {
    fontSize: typography.fontSize.xs,
    color: colors.textMuted,
    textAlign: "center",
    lineHeight: 16,
    paddingTop: spacing[2],
  },
});
