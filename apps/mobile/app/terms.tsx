import { BulletRow, ScreenHeader } from "@/components/FigmaUI";
import React from "react";
import {
  View,
  ScrollView,
  TouchableOpacity,
  StyleSheet,
} from "react-native";
import Text, { ReadingText } from "@/components/Text";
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
import { OPERATOR, legalRows } from "@/constants/legal";

export default function TermsScreen() {
  const router = useRouter();
  const insets = useSafeAreaInsets();

  return (
    <View style={styles.container}>
      <ScreenHeader title="이용약관" back />

      <ScrollView
        style={styles.scroll}
        contentContainerStyle={[
          styles.content,
          { paddingBottom: Math.max(insets.bottom, spacing[8]) + spacing[4] },
        ]}
        showsVerticalScrollIndicator={false}
      ><ReadingText>
        <Text style={styles.effectiveDate}>시행일: 2026년 12월 8일</Text>

        <Text style={styles.intro}>
          이 약관은 마지미 운영자(이하 "운영자")가 제공하는 청년 정책, 장학금,
          기업 혜택 정보 서비스 마지미(이하 "서비스")의 이용 조건과 절차, 운영자와
          이용자의 권리와 의무를 정합니다.
        </Text>

        <Section title="제1조 운영자 정보와 약관 게시">
          <View style={styles.contactCard}>
            {legalRows([
              ["서비스명", "마지미 (Mazimi)"],
              ["운영자", OPERATOR.name],
              ["대표자", OPERATOR.representative],
              ["주소", OPERATOR.address],
              ["문의 이메일", OPERATOR.email],
            ]).map(([label, value], i, rows) => (
              <ContactRow key={label} label={label} value={value} isLast={i === rows.length - 1} />
            ))}
          </View>
          <Para>
            iOS 앱은 팀원 {OPERATOR.appStoreSeller}의 Apple 개발자 계정으로 배포하므로 App Store 판매자 이름에
            {" "}{OPERATOR.appStoreSeller}이 표시됩니다. 서비스 운영과 문의 답변은 운영자가 맡습니다.
          </Para>
          <Para>
            이 약관과 개인정보처리방침은 앱의 내 정보 화면에서 언제든 볼 수 있으며,
            이용자가 요청하면 사본을 보내 드립니다.
          </Para>
        </Section>

        <Section title="제2조 정의">
          <BulletList
            items={[
              "이용자: 이 약관에 따라 서비스를 이용하는 사람을 말하며, 로그인하지 않고 둘러보는 사람을 포함합니다.",
              "회원: 카카오, Google 또는 Apple 계정으로 가입해 마지미 계정을 만든 이용자를 말합니다.",
              "제공기관: 혜택을 공고하고 지원 대상자를 정하는 정부, 지방자치단체, 공공기관, 대학, 기업, 금융회사 등을 말합니다.",
              "혜택 정보: 제공기관이 공개한 공고와 자료를 모아 서비스가 정리한 정보를 말합니다.",
              "AI 기능: 생성형 인공지능 모델을 이용해 요청을 해석하거나 안내 문장을 만드는 기능을 말하며, AI 혜택 비서와 혜택 질문의 AI 요약이 여기에 해당합니다.",
            ]}
          />
        </Section>

        <Section title="제3조 약관의 효력과 변경">
          <BulletList
            items={[
              "이 약관은 서비스 화면에 게시하며, 이용자가 회원가입(소셜 로그인) 때 동의하면 효력이 생깁니다.",
              "운영자는 관련 법령을 위반하지 않는 범위에서 약관을 변경할 수 있습니다. 변경할 때는 변경 내용, 시행일, 변경 사유를 시행일 7일 전부터 앱 공지로 알립니다.",
              "회원에게 불리하거나 중요한 내용을 변경할 때는 시행일 30일 전부터 알리고, 앱 알림 등으로 회원에게 따로 알립니다.",
              "운영자가 변경을 알리면서 시행일까지 거부 의사를 표시하지 않으면 동의한 것으로 본다는 뜻을 명확하게 따로 알렸는데도 회원이 거부 의사를 표시하지 않으면, 변경된 약관에 동의한 것으로 봅니다.",
              "변경된 약관에 동의하지 않는 회원은 시행일 전후 언제든 탈퇴할 수 있습니다.",
              "개인정보 처리에 새로 동의가 필요한 변경은 계속 이용만으로 동의한 것으로 보지 않고 따로 동의를 받습니다.",
            ]}
          />
        </Section>

        <Section title="제4조 회원가입">
          <BulletList
            items={[
              "만 14세 이상만 가입할 수 있습니다. 만 14세 미만의 개인정보는 법정대리인의 동의 없이 처리할 수 없으므로, 만 14세 미만으로 확인된 계정은 제10조의 절차 없이 바로 삭제합니다.",
              "카카오, Google 또는 Apple 계정으로 가입합니다(Apple 로그인은 iPhone 앱에서만 제공). 로그인 방식별 계정과 기록은 자동으로 합쳐지지 않습니다.",
              "회원은 본인의 계정으로 가입하고 사실에 맞는 정보를 입력해야 합니다. 입력한 정보가 사실과 다르면 추천과 안내가 정확하지 않을 수 있습니다.",
            ]}
          />
        </Section>

        <Section title="제5조 서비스 내용">
          <BulletList
            items={[
              "혜택 정보 제공: 공고 요약, 지원 조건, 신청 기간, 공고 원문과 공식 신청처 링크",
              "맞춤 추천: 회원이 입력한 조건과 공고 조건을 비교해 맞을 가능성이 있는 혜택을 보여 주는 기능",
              "신청 도우미: 접수 방식 안내, 준비 서류 체크 목록, 회원이 직접 기록하는 신청 이력",
              "서류 보관함: 회원이 등록한 서류를 회원의 기기에만 암호화해 보관하는 기능",
              "서류 작성 도우미: 기관이 공개한 빈 양식에 회원이 입력하고 확인한 내용을 회원의 기기 안에서 옮겨 적는 본인 작성 보조 기능(금융상품 신청서는 지원하지 않음)",
              "AI 혜택 비서와 혜택 질문: 운영자가 제공을 시작한 경우에 한함",
              "알림: 마감 알림, 공고 변경 알림 등 회원이 켠 알림",
            ]}
          />
          <Para>
            서비스는 무료입니다. 유료 기능이나 광고를 도입하려면 시행 전에 이 약관을
            변경하고 제3조에 따라 알립니다.
          </Para>
        </Section>

        <Section title="제6조 마지미의 역할과 한계">
          <Para style={styles.highlightBox}>
            마지미는 제공기관이 공개한 혜택 정보를 정리해 보여 주는 정보 서비스입니다.
            운영자는 신청서를 대신 작성하거나 제공기관에 제출하지 않으며, 지원 대상
            선정과 지급에 관여하지 않습니다.
          </Para>
          <BulletList
            items={[
              "추천과 조건 확인 결과는 회원이 입력한 정보와 공고에 적힌 조건을 규칙으로 비교한 참고 정보입니다. 지원 자격과 선정 여부는 제공기관이 정합니다.",
              "공고는 제공기관 사정으로 바뀌거나 늦게 반영될 수 있습니다. 신청 전에는 공고 원문과 제공기관의 공식 안내에서 최신 내용을 확인해 주세요.",
              "놓친 돈 계산기 등이 보여 주는 금액은 공고에 적힌 금액을 더한 추정치이며 실제로 받을 금액이 아닙니다.",
              "금융상품 정보는 금융감독원 금융상품통합비교공시 등 공개된 정보를 보여 주는 것입니다. 운영자는 금융상품을 판매하거나 판매를 대리, 중개하지 않고, 금융상품 자문을 하지 않으며, 금융회사로부터 대가를 받지 않습니다. 금리, 가입 조건, 위험은 해당 금융회사에서 확인해 주세요.",
              "서류 작성 도우미로 작성한 내용의 정확성 확인과 제출은 회원이 직접 합니다. 제안값은 회원이 확인해야 양식에 반영됩니다.",
            ]}
          />
        </Section>

        <Section title="제7조 AI 기능 고지">
          <BulletList
            items={[
              "AI 혜택 비서와 혜택 질문의 AI 요약은 생성형 인공지능을 이용해 운용됩니다. AI가 쓴 요약에는 AI가 썼다는 표시를 합니다.",
              "AI가 만든 문장에는 틀리거나 빠진 내용이 있을 수 있습니다. 조건 충족 여부, 금액, 기간은 AI의 문장이 아니라 저장된 공고 정보와 규칙으로 정합니다.",
              "관심 저장, 알림, 신청 상태 기록, 프로필 수정처럼 정보를 바꾸는 작업은 회원이 확인 카드에서 승인한 경우에만 실행합니다. 제공기관 사이트 로그인, 신청서 제출, 결제는 하지 않습니다.",
              "AI 기능에서 처리하는 개인정보는 개인정보처리방침에 따릅니다.",
            ]}
          />
        </Section>

        <Section title="제8조 알림">
          <BulletList
            items={[
              "마감 알림은 회원이 알림을 켠 혜택에 대해서만 보냅니다. 공고 변경 알림, 주간 할 일 브리핑, 멈춘 준비 알림 등 AI 비서 알림은 회원이 켠 항목만 보냅니다.",
              "모든 알림은 앱의 알림 설정과 기기 설정에서 언제든 끌 수 있습니다.",
              "운영자는 영리 목적의 광고성 정보를 보내지 않습니다. 회원이 요청하지 않은 새 혜택 추천이나 광고성 정보를 보내려면 광고성 정보 수신 동의를 따로 받습니다.",
            ]}
          />
        </Section>

        <Section title="제9조 회원의 의무">
          <Para>회원은 다음 행위를 해서는 안 됩니다.</Para>
          <BulletList
            items={[
              "다른 사람의 계정이나 개인정보를 도용하는 행위",
              "서비스 운영을 방해하거나, 허용되지 않은 방법으로 서버와 데이터에 접근하는 행위",
              "프로그램을 이용해 혜택 정보를 대량으로 수집하거나, 서비스 정보를 영리 목적으로 이용하는 행위",
              "AI 기능의 제한을 우회하거나 AI 기능으로 다른 사람의 정보를 얻으려는 행위",
              "운영자나 제3자의 지식재산권 등 권리를 침해하는 행위",
              "그 밖에 관련 법령을 위반하는 행위",
            ]}
          />
          <Para>
            AI 혜택 비서와 질문 입력란에는 주민등록번호, 계좌번호, 건강 정보처럼 민감한
            정보나 다른 사람의 개인정보를 입력하지 말아 주세요.
          </Para>
        </Section>

        <Section title="제10조 이용 제한">
          <BulletList
            items={[
              "회원이 제9조를 위반하면 운영자는 위반의 정도에 따라 경고, 기간을 정한 이용 제한, 이용 계약 해지(계정 삭제)를 할 수 있습니다.",
              "운영자는 조치하기 전에 사유와 기간을 앱으로 알리고 회원에게 이의를 제기할 기회를 줍니다. 서비스 운영에 심각한 장애가 생기는 등 급한 경우에는 먼저 조치하고 바로 알립니다.",
              "회원의 이의가 정당하면 운영자는 즉시 제한을 풉니다.",
            ]}
          />
        </Section>

        <Section title="제11조 회원 탈퇴">
          <BulletList
            items={[
              "회원은 마이페이지 계정 관리의 회원 탈퇴 메뉴에서 언제든 탈퇴할 수 있습니다.",
              "탈퇴하면 계정, 프로필, 저장한 혜택, 알림 설정, 신청 기록, AI 비서 대화 기록을 삭제합니다. AI 비서 실행 기록, 푸시 발송 기록, 복구용 백업 등 개인정보처리방침 제3조에 적은 정보는 그 조항에 따라 계정과의 연결을 끊거나 정한 기간이 지난 뒤 삭제합니다.",
              "탈퇴하면 이 기기에 있는 서류 보관함 파일도 삭제합니다. 다른 기기나 앱으로 내보낸 사본은 회원이 직접 삭제해야 합니다.",
              "탈퇴 후 다시 가입하면 새 계정이 만들어지고 삭제한 기록은 복원되지 않습니다.",
            ]}
          />
        </Section>

        <Section title="제12조 서비스의 변경과 중단">
          <BulletList
            items={[
              "운영자는 제공기관 자료의 변경, 법령 변경, 기술상 필요 등 상당한 이유가 있으면 서비스 내용을 변경할 수 있습니다. 회원에게 불리한 변경은 시행 30일 전까지 앱 공지와 앱 알림으로 알립니다.",
              "서비스 전체를 종료할 때는 종료일 30일 전까지 앱 공지와 앱 알림으로 알리고, 회원이 자신의 기록을 확인할 수 있게 합니다.",
              "설비 점검, 통신 장애, 제공기관의 자료 제공 중단 등으로 서비스가 일시 중단될 수 있으며, 미리 알리기 어려운 경우에는 중단 후 바로 알립니다.",
            ]}
          />
        </Section>

        <Section title="제13조 권리의 귀속">
          <BulletList
            items={[
              "서비스의 화면 디자인, 로고, 운영자가 작성한 글과 소프트웨어에 대한 권리는 운영자 또는 정당한 권리자에게 있습니다.",
              "공고 원문, 제공기관 로고, 제공기관이 만든 자료에 대한 권리는 해당 제공기관에 있습니다. 서비스는 출처와 원문 링크를 함께 표시하고, 공공누리 등 이용 조건이 정해진 자료는 그 조건에 따라 이용합니다.",
              "회원이 입력한 정보와 기록에 대한 권리는 회원에게 있습니다.",
              "회원은 운영자가 작성하거나 편집한 콘텐츠를 운영자의 동의 없이 영리 목적으로 복제, 배포, 판매할 수 없습니다. 공고 원문 등 제공기관의 자료는 해당 기관이 정한 이용 조건을 따릅니다.",
            ]}
          />
        </Section>

        <Section title="제14조 서류 보관함">
          <BulletList
            items={[
              "서류 보관함의 파일은 회원의 기기에만 암호화해 저장하며 운영자의 서버로 보내지 않습니다.",
              "운영자가 보관하지 않으므로 기기 분실, 초기화, 앱 삭제 시 파일을 복구할 수 없습니다. 중요한 서류는 회원이 따로 보관해 주세요.",
              "보관한 서류가 진본인지, 최신인지는 회원이 확인합니다.",
            ]}
          />
        </Section>

        <Section title="제15조 책임의 제한">
          <BulletList
            items={[
              "운영자는 고의 또는 과실로 회원에게 손해를 입힌 경우 관련 법령에 따라 배상합니다.",
              "운영자는 고의 또는 과실이 없는 한 다음 손해에 대해 책임을 지지 않습니다: 제공기관 공고의 오류나 변경, 제공기관의 선정과 지급 결과, 회원이 사실과 다르게 입력한 정보로 생긴 결과, 회원의 기기와 계정 관리 소홀, 천재지변과 카카오, Google, Apple, 푸시 서비스 등 제3자 서비스의 장애.",
            ]}
          />
        </Section>

        <Section title="제16조 분쟁 해결과 관할">
          <BulletList
            items={[
              "이 약관은 대한민국 법률에 따라 해석합니다.",
              "서비스 이용과 관련한 분쟁은 먼저 제1조의 문의 이메일로 협의해 해결합니다.",
              "소송이 필요한 경우 「민사소송법」에 따른 관할 법원에 제기합니다.",
              "개인정보 관련 분쟁은 개인정보 분쟁조정위원회에 조정을 신청할 수 있습니다.",
            ]}
          />
        </Section>

        <Text style={styles.footer}>
          이 약관은 2026년 12월 8일부터 시행합니다.
        </Text>
      </ReadingText></ScrollView>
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
  highlightBox: {
    fontSize: typography.fontSize.sm,
    color: colors.onPrimaryFixedVariant,
    lineHeight: 20,
    backgroundColor: colors.primaryFixed,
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
