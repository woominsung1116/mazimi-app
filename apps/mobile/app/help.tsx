import { Link } from "expo-router";
import { ScrollView, View } from "react-native";
import Text, { ReadingText } from "@/components/Text";
import { ScreenHeader, ui } from "@/components/FigmaUI";
export default function HelpScreen() { return <View style={ui.screen}><ScreenHeader title="도움말" back /><ScrollView contentContainerStyle={[ui.content, { paddingTop: 24 }]}><ReadingText>{[
 ["마지미는 정부 서비스인가요?", "마지미는 정부나 공공기관을 대표하지 않는 민간 정보 서비스예요. 혜택 상세 화면에서 제공 기관과 공식 공고를 확인해 주세요. 신청과 심사는 해당 기관이 담당해요."],
 ["추천된 혜택은 모두 받을 수 있나요?", "추천은 입력한 조건을 바탕으로 한 안내예요. 가입 상태, 증빙 서류, 예산 소진 여부와 제공 기관 심사에 따라 결과가 달라져요."],
 ["자동으로 신청이 완료되나요?", "마지미가 신청 정보와 서류 준비를 도와드려요. 본인인증, 약관 동의와 최종 제출은 공식 신청처에서 직접 진행해 주세요. 준비 완료와 접수 완료는 별도로 관리해요."],
 ["기업혜택 정보가 달라요", "혜택은 기업 사정에 따라 바뀔 수 있어요. 상세 화면의 ‘공식 안내 페이지로 이동’에서 최신 조건을 확인해 주세요."],
 ["회원 탈퇴는 어떻게 하나요?", "마이페이지에서 계정 관리, 회원 탈퇴 순서로 선택해 주세요. 탈퇴하면 프로필과 신청 기록이 삭제돼요. 기관에 제출한 신청은 그대로 유지돼요."],
 ["비서 답변이 잘못됐어요", "답변 아래에서 ‘답변 신고’를 누르고 ‘신고하기’를 선택해 주세요. 대화 기록에서도 신고할 수 있어요. 신고 표시는 대화와 함께 삭제돼요. 신고한 답변은 이후 학습 자료에서 제외해요."],
 ["개인정보 열람과 삭제 요청", "개인정보처리방침 제14조의 연락처로 문의해 주세요. 비밀번호, 인증번호, 서류 사진은 보내지 마세요."],
].map(([title, body]) => <View key={title} style={{ marginBottom: 28 }}><Text style={ui.cardTitle}>{title}</Text><Text style={[ui.cardSummary, { fontSize: 13, lineHeight: 20 }]} selectable>{body}</Text></View>)}<Link href="/privacy-policy" asChild><Text accessibilityRole="link" style={ui.cardTitle}>개인정보처리방침 및 연락처 보기</Text></Link></ReadingText></ScrollView></View>; }
