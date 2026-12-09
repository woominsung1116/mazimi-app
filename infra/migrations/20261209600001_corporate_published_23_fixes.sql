-- The 23 published corporate offers, rewritten per the planning team's
-- 2026-12-08 instructions (게시 중 기업 혜택 23건 수정 지침, with its
-- 2026-12-09 addendum), and held offer #42 retired. Idempotent and
-- additive: nothing is deleted, every changed row is copied whole to
-- corporate_audit_fix_backup first, and a fix whose key is already in the
-- backup is skipped.
--
-- What changes:
-- - edit: our own short Korean summary replaces the shown text (the
--   `원문:` / `유의사항(원문):` quotations go), and the conditions a user
--   needs are written as normalized_payload.conditions (the detail page's
--   조건 lines). Copied text left in another public text column
--   (eligibility_condition, application_method, submission_documents,
--   screening_method, application_steps) is cleared. The quotes stay where
--   they already live, as internal evidence (corporate_offer_facts).
--   normalized_payload.display becomes 'curated': no automatic publish
--   rewrites the title, summary or conditions of such a row. A fresh
--   extraction of its page replaces its facts and monitor baseline only and
--   leaves it hidden under a curated_review hold (publish.rs
--   hold_curated_for_review, 20261209600000) that only a person's source
--   review lifts; that review re-baselines the facts on the page as it
--   reads, so the next evidence pass keeps it shown. The recommendation
--   list keeps it 확인 필요 like an auto-published offer.
-- - Dates: curated text never states a date (an end date, a period's
--   last day). A door re-read keeps a curated row's text and moves only
--   benefit_valid_until, so a date in the text would go stale unseen.
-- - Numbers: a number is written only when the planning instructions state
--   it AND the official page read on 2026-12-09 (one plain GET, recorded per
--   row in `evidence`: URL, time, sha256 of the response body) shows it; the
--   page sentences that state each number shown, and each condition the
--   instructions asked to confirm, are `evidence.supports`, copied to the
--   backup's `after.evidence` (internal, never served). The worker registers
--   each of them as a fact of the row (evidence.rs seed_curated_supports),
--   so a sentence the page stops stating holds the row for a person; a
--   support marked `"fact": false` (a button or form label, a link fragment:
--   page chrome, not an offer term) stays internal evidence only. Only
--   sentences the evidence reader sees are supports: a claim resting on a
--   collapsed panel is not shown. Pages that answered with a bot wall
--   (Canva, Miro: `403, not read`) give no page-only number; their text says
--   "공식 페이지에서 확인".
-- - canva_campus: Canva for Education becomes Canva for Campus
--   (https://www.canva.com/for-campus/). The new page is watched instead of
--   the old one (old monitors retired; an evidence_auto monitor, the only
--   kind a corporate programme gets since 20261112, and a curated_review
--   hold on the new page), the Education quotes are retired, and the offer
--   stays hidden until it has evidence (planning decision D): the evidence
--   pass queues the new page for fresh extraction, which records its first
--   facts under the hold, and an admin source review then restores it (a
--   review before any fact exists is refused).
-- - miro_hidden: hidden as an operator hold (`manual`, the admin unpublish
--   convention, never reversed by automation): new Education sign-ups were
--   reported stopped and the official page could not be re-read.
-- - skt_duplicate (held #42, 라이트 59 청년 추가 혜택): a bundle whose movie
--   and roaming parts are the two published SKT offers. Retired
--   (`duplicate`, duplicate_of the movie offer, the planning "중복 제거"),
--   its monitors retired and open holds resolved as for Miro. Users'
--   bookmarks, saved states and alerts stay on it, untouched.
--
-- Guards: every row is matched by id, corporate_benefit and the host of
-- the official page the instructions name; a row that drifted is skipped
-- with a NOTICE.
--
-- Applied-count gate (run after deploy; scripts/sql/check-20261209-corporate-23.sql):
-- 24 keys expected, any missing key is a skipped row to look at.
--   SELECT count(*) FROM corporate_audit_fix_backup WHERE fix_key ~ '^20261209:[a-z_]+$';  -- 24
--   SELECT e.key AS missing FROM jsonb_array_elements_text('["samsung","starbucks","canva_campus",
--       "miro_hidden","ediya","daiso","nike","axure","bootstrap_studio","polypane","spotify","paperpile",
--       "zeplin","capture_one","imgbot","dashlane","deepscan","native_instruments","working_copy",
--       "popsql","reason_studios","skt_cgv","skt_roaming","skt_duplicate"]') e(key)
--   WHERE NOT EXISTS (SELECT 1 FROM corporate_audit_fix_backup b WHERE b.fix_key = '20261209:' || e.key);
--
-- Rollback (do not run automatically):
--   UPDATE programs p SET title = b.before->>'title', summary = b.before->>'summary',
--       official_url = b.before->>'official_url', admin_official_url = b.before->>'admin_official_url',
--       eligibility_condition = b.before->>'eligibility_condition',
--       application_method = b.before->>'application_method',
--       submission_documents = b.before->>'submission_documents',
--       screening_method = b.before->>'screening_method',
--       application_steps = b.before->'application_steps',
--       normalized_payload = b.before->'normalized_payload',
--       is_active = (b.before->>'is_active')::boolean, program_status = b.before->>'program_status',
--       retired_at = (b.before->>'retired_at')::timestamptz,
--       retirement_reason = b.before->>'retirement_reason', source_health = b.before->>'source_health'
--   FROM corporate_audit_fix_backup b
--   WHERE b.program_id = p.id AND b.fix_key LIKE '20261209:%' AND b.before ? 'title';
--   -- Monitors, holds and facts: b.after->'monitors_retired' / 'facts_retired'
--   -- list the rows set to retired.

DO $fix$
DECLARE
  spec JSONB := $spec$
[
  {"key": "samsung", "kind": "edit", "id": "9810c58d-1a30-4ed8-99f4-6bef26ee168d", "host": "samsungebiz.com",
   "evidence": {"url": "https://www.samsungebiz.com/event/galaxycampus/about/?anc=condition", "read_at": "2026-12-09T05:12:55Z", "sha256": "47f49ecd873ce7e6245ab7d9ac953e431472028292e65bc1372a731ab3dbb8fa"},
   "summary": "삼성 갤럭시 캠퍼스 회원으로 가입하면 갤럭시 제품 교육할인과 회원 전용 이벤트를 이용할 수 있습니다. 할인 가격은 제품과 시기에 따라 달라지므로 구매 전에 공식 스토어에서 확인해야 합니다.",
   "conditions": "대학(원)생: 학교 이메일, 카카오 톡학생증 또는 재학 증빙 서류로 인증 · 고등학생: 본인인증 또는 학생증·재학증명서 · 대학 교직원, 초·중·고 교사: 재직증명서로 인증"},
  {"key": "starbucks", "kind": "edit", "id": "f5a9c323-beb4-4e1b-8dfc-12436b4693d6", "host": "starbucks.co.kr",
   "evidence": {"url": "https://www.starbucks.co.kr/msr/msreward/level_benefit.do", "read_at": "2026-12-09T05:12:55Z", "sha256": "2e139686575a22d1bdf8e08b94fc6235757726cf0302c00b0feb38201388a472", "supports": [{"shown": "사이즈업 2개", "sentence": "내가 적립한 별 2개를 사용하여 사이즈업 쿠폰으로 즉시 교환!"}, {"shown": "커피 8개", "sentence": "내가 적립한 별 8개를 사용하여 카페 아메리카노, 카페 라떼, 브루드 커피 쿠폰으로 즉시 교환!"}, {"shown": "음료 12개", "sentence": "내가 적립한 별 12개를 사용하여 제조 음료 무료 쿠폰으로 즉시 교환!"}]},
   "summary": "스타벅스 리워드 회원은 Welcome, Green, Gold 등급에 따라 혜택이 달라집니다. 가입 후 별이 적립되는 첫 구매를 하면 다음 날 아메리카노 무료 쿠폰을 받고, 모은 별은 사이즈업, 커피, 음료 쿠폰 등으로 바꿀 수 있습니다.",
   "conditions": "스타벅스 카드를 등록한 리워드 회원 · 아메리카노 쿠폰은 가입만으로는 받을 수 없고 별이 적립되는 첫 구매 다음 날 지급 · 별 교환: Green 이상 사이즈업 2개, 커피 8개 / Gold 음료 12개 · 등급 혜택은 등록한 스타벅스 카드 등 안내된 결제수단으로 결제할 때 적용"},
  {"key": "canva_campus", "kind": "canva", "id": "17ef92b6-d906-43af-a843-f764c1dc7098", "host": "canva.com",
   "evidence": {"url": "https://www.canva.com/for-campus/", "read_at": "2026-12-09T05:12:55Z", "status": "403, not read"},
   "title": "Canva for Campus 대학 도입 학생 이용",
   "official_url": "https://www.canva.com/for-campus/",
   "summary": "Canva for Campus를 도입한 대학에 소속된 학생은 학교를 통해 Canva를 이용할 수 있습니다. 제공 범위와 비용은 공식 페이지와 소속 대학에서 확인해야 합니다.",
   "conditions": "Canva for Campus를 도입한 대학의 소속 학생 · 도입 여부와 이용 조건은 공식 페이지와 소속 대학에서 확인"},
  {"key": "miro_hidden", "kind": "hide", "id": "b2fbd760-a129-4f0f-80e2-a1faeeaf6f93", "host": "help.miro.com",
   "evidence": {"url": "https://help.miro.com/hc/en-us/articles/360017730473-Education-plan", "read_at": "2026-12-09T05:12:56Z", "status": "403, not read"},
   "title": "Miro Education 플랜",
   "summary": "Miro Education 플랜 안내입니다. 현재 신청할 수 있는지는 공식 페이지에서 확인해야 합니다.",
   "note": "2026-12-09 기획 지침: 신규 Education 신청 중단 보고, 공식 안내 재확인(2026-12-09 재조회도 403) 전 비공개"},
  {"key": "ediya", "kind": "edit", "id": "b06db54b-b298-4de6-a744-da1b446f5275", "host": "members.ediya.com",
   "evidence": {"url": "https://members.ediya.com/guide/membership", "read_at": "2026-12-09T05:12:56Z", "sha256": "d74536ea2056bbe117d27c6953e57b1a2384df646c728798159e0150642d8aac", "supports": [{"shown": "1잔에 1개", "sentence": "매장 제조 음료 1잔당 스탬프 1개가 적립됩니다."}, {"shown": "1년 유효", "sentence": "스탬프 유효기간은 스탬프별 1년입니다."}, {"shown": "5개 이상(최초 1회)", "sentence": "WHITE 스탬프 5개 이상 적립 시 WHITE 쿠폰팩 증정 (최초 1회)"}, {"shown": "20개 이상(연 1회)", "sentence": "BLUE 스탬프 20개 이상 적립 시 BLUE 쿠폰팩 증정 (연 1회)"}, {"shown": "운영에 따라 바뀔 수 있어", "sentence": "※ 회원 전용 프로모션은 운영에 따라 변경될 수 있습니다."}]},
   "summary": "이디야멤버스 회원은 매장 제조 음료를 살 때마다 스탬프를 모으고, 모은 스탬프 수에 따라 등급이 올라 등급 쿠폰팩을 받을 수 있습니다. 쿠폰팩 구성은 운영에 따라 바뀔 수 있어 공식 안내에서 확인해야 합니다.",
   "conditions": "이디야멤버스 회원 · 스탬프는 매장 제조 음료 1잔에 1개, 스탬프마다 1년 유효 · WHITE 쿠폰팩은 스탬프 5개 이상(최초 1회), BLUE 쿠폰팩은 20개 이상(연 1회)"},
  {"key": "daiso", "kind": "edit", "id": "435bcc1e-61c7-47d1-8492-c05951f62e61", "host": "daiso.co.kr",
   "evidence": {"url": "https://www.daiso.co.kr/cs/faq?cid=21", "read_at": "2026-12-09T05:12:56Z", "sha256": "52d2c250f1d1edae47342fd415c6a7ca243c13cfca60ee2a3721ede0b9bd11be", "supports": [{"shown": "0.1%", "sentence": "다이소 멤버십 고객님께 제공하는 혜택으로, 결제금액의 0.1%가 적립됩니다."}, {"shown": "1포인트를 1원", "sentence": "적립된 포인트는 다이소몰/다이소 매장에서 상품 구매 시 1포인트=1원의 가치로 사용할 수 있습니다."}, {"shown": "500원 이하", "sentence": "포인트 적립 금액은 소수점 이하 절삭하여 적립되며, 500원 이하 구매 시 포인트는 적립되지 않습니다."}, {"shown": "50P 단위", "sentence": "포인트는 매장 및 다이소몰 주문 시 50P단위로 사용할 수 있습니다."}]},
   "summary": "다이소 멤버십 회원은 다이소 매장과 다이소몰에서 결제한 금액의 0.1%를 포인트로 모으고, 1포인트를 1원처럼 쓸 수 있습니다.",
   "conditions": "쿠폰, 배송비, 포인트 사용액을 뺀 실결제 금액에 0.1% 적립 · 500원 이하 구매는 적립되지 않음 · 포인트는 50P 단위로 사용 · 일부 매장은 포인트 사용 불가"},
  {"key": "nike", "kind": "edit", "id": "5fa3af29-0c99-489b-8ebd-1ef063bf25b4", "host": "nike.com",
   "evidence": {"url": "https://www.nike.com/kr/membership/student-discount-program", "read_at": "2026-12-09T05:12:56Z", "sha256": "e4b85fd35f3397b1c82b7d859a709c41bc1a345af4ed870cba00af13c84d5c3a", "supports": [{"shown": "10%", "sentence": "학생 인증 후 10% 할인 혜택을 제공해 드립니다."}, {"shown": "30일마다", "sentence": "*30일마다 인증 갱신 시, 할인 쿠폰이 재발급됩니다."}]},
   "summary": "나이키 대학생 할인 프로그램에서 대학생 인증을 마치면 10% 할인 혜택을 받을 수 있습니다. 인증은 30일마다 갱신해야 하고, 갱신하면 할인 쿠폰이 다시 발급됩니다.",
   "conditions": "대학생 인증 필요 · 30일마다 인증 갱신"},
  {"key": "axure", "kind": "edit", "id": "f944afc6-cecd-4f12-a589-b3b88b5300f1", "host": "axure.com",
   "evidence": {"url": "https://www.axure.com/edu", "read_at": "2026-12-09T05:12:57Z", "sha256": "802386f2ee97b2e2a48af336fb926e4116e5cdb58fb5a08b7bee96dc31ef857a", "supports": [{"shown": "1년 구독, 1년씩 연장", "sentence": "Students: Click the button below to request a one-year Axure RP subscription each year you are enrolled in school."}, {"shown": "신청서 제출 후 승인", "sentence": "As soon as your application is approved, we'll send you an email with activation instructions."}]},
   "summary": "학위 과정에 재학 중인 학생은 Axure RP 1년 구독을 무료로 신청할 수 있습니다. 계속 재학 중이면 매년 다시 신청해 1년씩 연장할 수 있습니다.",
   "conditions": "학위 과정 재학생 · 교육과 학습 용도로만 사용(상업적 이용 불가) · 신청서 제출 후 승인"},
  {"key": "bootstrap_studio", "kind": "edit", "id": "76add9b9-cb4d-4d0d-a090-fb46bfc0949b", "host": "bootstrapstudio.io",
   "evidence": {"url": "https://bootstrapstudio.io/contact-us", "read_at": "2026-12-09T05:12:57Z", "sha256": "a4c0a9929242401ff4ee6161bcf89f56d4d66d3229ad07d59c5643713b624b46"},
   "summary": "학생은 재학 기간 동안 Bootstrap Studio 비상업용 라이선스를 무료로 받을 수 있습니다. GitHub Student Developer Pack이나 학교 이메일로 신청합니다.",
   "conditions": "재학생 · 비상업적 용도로만 사용 · GitHub Student Developer Pack 또는 학교 이메일로 신청"},
  {"key": "polypane", "kind": "edit", "id": "901772a5-08cf-4f45-afdc-d3b3c4e48ef0", "host": "polypane.app",
   "evidence": {"url": "https://polypane.app/special-offers/", "read_at": "2026-12-09T05:13:00Z", "sha256": "f07a9e0e563f04c5e096422ddc2e40cf2501bfdb54426a81a014583bb1477cd5", "supports": [{"shown": "1년 동안 무료", "sentence": "The GitHub Student Developer Pack includes a full year of Polypane, free."}]},
   "summary": "GitHub Student Developer Pack 인증을 받은 학생은 Polypane을 1년 동안 무료로 이용할 수 있습니다.",
   "conditions": "GitHub Student Developer Pack 인증 학생 · 제공 요금제는 공식 페이지에서 확인"},
  {"key": "spotify", "kind": "edit", "id": "0daf688b-691c-44d6-9e5a-f3ea9f481a34", "host": "spotify.com",
   "evidence": {"url": "https://www.spotify.com/kr-ko/student/", "read_at": "2026-12-09T05:13:00Z", "sha256": "4315063d2af76183949b07ccfe4d37fdfe6e7f78eabe3e9bd34863eff0e8c9f7", "supports": [{"shown": "18세 이상, 최대 4년", "sentence": "승인된 대학 교육 기관에 등록된 학생이며 18세 이상인 경우 혜택 제공 대상이며, 최대 4년간 Premium 학생 요금제를 이용하실 수 있습니다."}, {"shown": "매월 6,600원", "sentence": "매월 ₩6,600이 청구됩니다."}, {"shown": "첫 달 무료", "sentence": "학생은 1개월 동안 무료로 Premium 서비스를 이용할 수 있습니다."}, {"shown": "체험 이력이 없는 경우만", "sentence": "이미 Premium을 체험해본 사용자는 이 혜택을 이용할 수 없습니다."}]},
   "summary": "승인된 대학 교육기관에 등록된 18세 이상 학생은 Spotify Premium 학생 요금제를 이용할 수 있으며, 공식 페이지 기준 매월 6,600원이 청구됩니다.",
   "conditions": "18세 이상 대학 재학생, 학생 인증 필요 · 첫 달 무료는 Premium 체험 이력이 없는 경우만 · 최대 4년 이용 · 재인증 시점은 공식 페이지에서 확인"},
  {"key": "paperpile", "kind": "edit", "id": "392a74c0-7e1b-47d1-b593-348b49fd4d1d", "host": "paperpile.com",
   "evidence": {"url": "https://paperpile.com/pricing/", "read_at": "2026-12-09T05:13:01Z", "sha256": "7cc4e30f10a135f52b601b89b1532578de2cd03bcb71524587cca49fe56a2360", "supports": [{"shown": "학생, 교직원, 연구자 50%", "sentence": "Academic discount: 50% off for students, faculty, researchers, and eligible nonprofits"}, {"shown": "연간 결제, 세금 추가 가능", "sentence": "* All plans billed annually, taxes may apply."}, {"shown": "인가된 대학, 공인 연구기관 또는 비영리 기관", "sentence": "Yes, if you are a student, faculty, or researcher affiliated with an accredited university, recognized research institution, or non-profit organization."}]},
   "summary": "대학, 연구기관, 비영리 기관에 소속된 학생, 교직원, 연구자는 Paperpile 요금제를 학술 할인으로 50% 할인받을 수 있습니다. 요금제는 연 단위로 결제하며 세금이 추가될 수 있습니다.",
   "conditions": "인가된 대학, 공인 연구기관 또는 비영리 기관에 소속된 학생, 교직원, 연구자 · 연간 결제 · 세금이 추가될 수 있음"},
  {"key": "zeplin", "kind": "edit", "id": "2a3adaab-ebe9-42ed-bdc9-424fa6db6ffc", "host": "zeplin.io",
   "evidence": {"url": "https://zeplin.io/students/", "read_at": "2026-12-09T05:13:02Z", "sha256": "6fb588d0fa11280e9bca244c408a535e647656c1d96ac0acc6ceaf2f7da1f5bf", "supports": [{"shown": "Basic 3 Pack 요금제 1년 무료", "sentence": "Get the Basic, 3 pack plan free for 1 year, for being a student."}, {"shown": "Team 요금제(5석) 1년 무료", "sentence": "Get the Team Plan free, 5 seats with unlimited reviewers for 1 year, for being a student."}]},
   "summary": "학생은 Zeplin 학생 대상 요금제를 1년 동안 무료로 이용할 수 있습니다. Basic 3 Pack 요금제와 Team 요금제(5석)가 있으며, 받을 수 있는 요금제는 공식 페이지에서 확인해야 합니다.",
   "conditions": "학생 인증 필요 · Basic 3 Pack 요금제 또는 Team 요금제(5석) 1년 무료 · 요금제는 공식 페이지에서 확인"},
  {"key": "capture_one", "kind": "edit", "id": "9ba42538-3a6e-4831-ad10-02320dd21fa8", "host": "captureone.com",
   "evidence": {"url": "https://www.captureone.com/en/education", "read_at": "2026-12-09T05:13:02Z", "sha256": "1dfc0eaf508a2725284616bfd0f7094bc7769fb41a1c8cc38405938e17f04e88", "supports": [{"shown": "75%", "sentence": "For students Verify and get 75% off Capture One"}]},
   "summary": "학생 인증을 마치면 Capture One을 75% 할인된 가격에 이용할 수 있습니다. 할인되는 플랜은 공식 페이지에서 확인해야 합니다.",
   "conditions": "학생 인증 필요 · 플랜은 공식 페이지에서 확인"},
  {"key": "imgbot", "kind": "edit", "id": "b671ff09-7510-4579-b6b8-dc860b742621", "host": "imgbot.net",
   "evidence": {"url": "https://imgbot.net/github-students/", "read_at": "2026-12-09T05:13:03Z", "sha256": "1a6792e6466a6f8b03bed8680d9cd2797591a825bae118c2a4add2998fdf1d26"},
   "summary": "학생은 Imgbot을 공개, 비공개 GitHub 저장소에 무료로 설치해 저장소 이미지 용량을 자동으로 줄일 수 있습니다.",
   "conditions": "GitHub 학생 인증 필요 · 무료로 쓸 수 있는 기간은 공식 페이지에서 확인"},
  {"key": "dashlane", "kind": "edit", "id": "9d85a783-8f94-4714-afdd-6f5a4d948838", "host": "dashlane.com",
   "evidence": {"url": "https://www.dashlane.com/github-students", "read_at": "2026-12-09T05:13:03Z", "sha256": "379e64c850d1d8a69d576f7f4d368f104ed76343385a4fa3efd217ed8903cdc8", "supports": [{"shown": "6개월", "sentence": "Github student developer pack offer: 6 months of free Dashlane Premium"}, {"shown": "학생 이메일", "sentence": "Enter your student email*", "fact": false}]},
   "summary": "GitHub Student Developer Pack을 가진 학생은 Dashlane Premium을 6개월 동안 무료로 이용할 수 있습니다.",
   "conditions": "GitHub Student Developer Pack 보유 학생 · 신청할 때 Dashlane 계정이 없어야 함 · 학생 이메일로 신청"},
  {"key": "deepscan", "kind": "edit", "id": "04e8de5e-cd27-4887-b141-2651856f73d4", "host": "deepscan.io",
   "evidence": {"url": "https://deepscan.io/github-student-pack", "read_at": "2026-12-09T05:13:04Z", "sha256": "2270760940a4fd123c8e1d88c9369d723b1fabba6eadaadb220be43a90ed6242", "supports": [{"shown": "6개월", "sentence": "As part of the GitHub Student Developer Pack, DeepScan gives a free 6-month trial for GitHub Students."}, {"shown": "1인당 1회", "sentence": "Note that there is a limit of one student offer redemption per user."}, {"shown": "DeepScan 기본 체험과 중복 적용 불가", "sentence": "The student offer is not stackable with our introductory trial."}]},
   "summary": "GitHub Student Developer Pack에 등록된 학생은 DeepScan을 6개월 동안 무료로 체험할 수 있습니다.",
   "conditions": "GitHub Student Developer Pack 등록 학생 · 1인당 1회 · DeepScan 기본 체험과 중복 적용 불가 · 무료 요금제 팀으로 신청"},
  {"key": "native_instruments", "kind": "edit", "id": "71438af3-b041-49f8-8391-1bb98b8679a0", "host": "native-instruments.com",
   "evidence": {"url": "https://www.native-instruments.com/pages/native-instruments-for-students-and-teachers", "read_at": "2026-12-09T05:13:04Z", "sha256": "a01458c1c441a8341aa94a212e343adafefae410d25bc58507c713a1b1b4ee73", "supports": [{"shown": "360 Plus 50%", "sentence": "50% off 360 Plus"}, {"shown": "360 Pro 50%", "sentence": "50% off 360 Pro"}, {"shown": "학생", "sentence": "For students", "fact": false}, {"shown": "이메일로 받은 할인 코드", "sentence": "Once verified, you will receive an email from identit-E with a EDU voucher code for the chosen product."}]},
   "title": "Native Instruments 360 학생 50% 할인",
   "summary": "학생은 Native Instruments 360 Plus, 360 Pro 구독을 50% 할인받을 수 있습니다. 결제 금액과 학생 인증 방법은 공식 페이지에서 확인해야 합니다.",
   "conditions": "학생 인증 필요 · 인증 후 이메일로 받은 할인 코드를 결제할 때 입력 · 대상은 360 Plus, 360 Pro 구독"},
  {"key": "working_copy", "kind": "edit", "id": "7cecb040-8d4c-4658-ab94-41b421cf6c95", "host": "workingcopy.app",
   "evidence": {"url": "https://workingcopy.app/education/", "read_at": "2026-12-09T05:13:05Z", "sha256": "c5d7392108d164c90a1051aadfc19683409c01574f11c8fdd64030dc7eda8044"},
   "title": "Working Copy 학생 Pro 기능 무료",
   "summary": "iPhone, iPad용 Git 앱 Working Copy의 Pro 기능을 학생 GitHub 계정으로 로그인한 동안 무료로 쓸 수 있습니다.",
   "conditions": "GitHub Student Developer Pack 학생 · 학생 GitHub 계정으로 로그인한 동안 Pro 기능 무료"},
  {"key": "popsql", "kind": "edit", "id": "f8ac7f1a-d3e1-459b-991d-994727b2a99f", "host": "popsql.com",
   "evidence": {"url": "https://popsql.com/github-students", "read_at": "2026-12-09T05:13:05Z", "sha256": "3da0dbd2047abef3254d7958046f2b2b32c61fa8d4de9a167c2689943428da87", "supports": [{"shown": "Business 요금제를 무료로", "sentence": "We've partnered with GitHub Education to offer students enrolled in the GitHub Student Developer Pack our Business plan for free."}, {"shown": "GitHub 계정으로 가입", "sentence": "Sign up with GitHub", "fact": false}]},
   "summary": "GitHub Student Developer Pack에 등록된 학생은 PopSQL Business 요금제를 무료로 이용할 수 있습니다.",
   "conditions": "GitHub Student Developer Pack 등록 학생 · GitHub 계정으로 가입"},
  {"key": "reason_studios", "kind": "edit", "id": "f4fba7ac-b527-4f55-aec6-7e8303c59e3e", "host": "reasonstudios.com",
   "evidence": {"url": "https://www.reasonstudios.com/school", "read_at": "2026-12-09T05:13:06Z", "sha256": "6f64e95bdbf86b743eaa0ee9ff8c73cd4b1968e821b4950558d7570a7e6064b7", "supports": [{"shown": "음악을 공부하는 학생, 연간 구독이나 라이선스", "sentence": "As a music student, you're entitled to an exclusive discount on Reason Annual Subscription or license."}, {"shown": "50%", "sentence": "50% OFF FOR STUDENTS"}]},
   "summary": "음악을 공부하는 학생은 Reason+ 연간 구독이나 Reason 영구 라이선스를 50% 할인받을 수 있습니다. 이메일로 학생임을 알리고 학생증으로 확인받으면 쿠폰 코드를 받습니다.",
   "conditions": "음악을 공부하는 학생 · 이메일로 재학 중인 학교를 알리고 학생증으로 확인"},
  {"key": "skt_cgv", "kind": "edit", "id": "7a1c2e30-6b1f-4f7e-9d61-0c3e9a5b1101", "host": "m.tworld.co.kr",
   "evidence": {"url": "https://m.tworld.co.kr/product/callplan?prod_id=NA00009829", "read_at": "2026-12-09T05:13:20Z", "sha256": "7f78b90004b877a7e93c9d7fa380a4f19f40e9db4ff8a809a3e0a51fff4d93e5", "supports": [{"shown": "만 34세 이하", "sentence": "만 34세 이하 베스트/ 라이트 요금제 가입 고객님께 제공됩니다."}, {"shown": "월 1장 50%", "sentence": "CGV 영화 관람권 월 1장 50% 할인"}, {"shown": "T 멤버십 앱 청년 혜택 페이지에서 예매", "sentence": "T 멤버십 앱의 청년 혜택 신청 페이지", "fact": false}, {"shown": "T 멤버십 앱 청년 혜택 페이지에서 예매", "sentence": "에서 커피 쿠폰 다운로드 및 영화 예매 가능", "fact": false}]},
   "summary": "SK텔레콤 베스트, 라이트 요금제를 쓰는 만 34세 이하 고객은 T 멤버십 앱 청년 혜택 페이지에서 CGV 영화 관람권을 월 1장 50% 할인받아 예매할 수 있습니다.",
   "eligibility": "만 34세 이하 SK텔레콤 베스트, 라이트 요금제 이용 고객",
   "conditions": "만 34세 이하 SK텔레콤 베스트, 라이트 요금제 이용 고객 · T 멤버십 앱 청년 혜택 페이지에서 예매 · 대상 영화와 예매 조건은 공식 페이지에서 확인"},
  {"key": "skt_roaming", "kind": "edit", "id": "7a1c2e30-6b1f-4f7e-9d61-0c3e9a5b1102", "host": "m.tworld.co.kr",
   "evidence": {"url": "https://m.tworld.co.kr/product/callplan?prod_id=NA00009829", "read_at": "2026-12-09T05:13:20Z", "sha256": "7f78b90004b877a7e93c9d7fa380a4f19f40e9db4ff8a809a3e0a51fff4d93e5", "supports": [{"shown": "만 34세 이하", "sentence": "만 34세 이하 베스트/ 라이트 요금제 가입 고객님께 제공됩니다."}, {"shown": "연 2회 50%", "sentence": "baro 요금제 50% 할인(연 2회)"}, {"shown": "청년로밍할인 신청", "sentence": "로밍 50% 할인: baro 요금제 가입 후 해외 이용 시작 전 '청년로밍할인' 신청 필수 (연 2회)"}]},
   "summary": "SK텔레콤 베스트, 라이트 요금제를 쓰는 만 34세 이하 고객은 baro 로밍 요금제를 연 2회 50% 할인받을 수 있습니다. baro 요금제에 가입한 뒤 해외에서 쓰기 전에 청년로밍할인을 신청해야 합니다.",
   "eligibility": "만 34세 이하 SK텔레콤 베스트, 라이트 요금제 이용 고객",
   "conditions": "만 34세 이하 SK텔레콤 베스트, 라이트 요금제 이용 고객 · 해외에서 쓰기 전에 청년로밍할인 신청"},
  {"key": "skt_duplicate", "kind": "retire_duplicate", "id": "0247bfc3-d6d2-404b-a43b-2da5fd54b4be", "host": "m.tworld.co.kr",
   "evidence": {"url": "https://m.tworld.co.kr/product/callplan?prod_id=NA00009785", "read_at": "2026-12-09T05:13:20Z", "sha256": "8ae5c76c5bbee72ef94ff2b37ae40733660214e07e1aae3b0740534edc469235"},
   "keep": "7a1c2e30-6b1f-4f7e-9d61-0c3e9a5b1101",
   "note": "2026-12-09 기획 지침: 라이트 59 묶음 혜택의 영화·로밍이 게시 중인 SKT 혜택 2건과 겹쳐 중복 제거"}
]
$spec$;
  f JSONB;
  p RECORD;
  k TEXT;
  host_of TEXT;
  keep UUID;
  old_candidates UUID[];
  new_candidate UUID;
  v_domain UUID;
  retired_monitors JSONB;
  retired_facts JSONB;
BEGIN
  FOR f IN SELECT * FROM jsonb_array_elements(spec) LOOP
    k := '20261209:' || (f->>'key');
    IF EXISTS (SELECT 1 FROM corporate_audit_fix_backup b WHERE b.fix_key = k) THEN
      CONTINUE;
    END IF;
    SELECT * INTO p FROM programs
    WHERE id = (f->>'id')::uuid AND program_type = 'corporate_benefit';
    IF NOT FOUND THEN
      RAISE NOTICE 'fix %: programme % not found, skipped', f->>'key', f->>'id';
      CONTINUE;
    END IF;
    host_of := regexp_replace(lower(substring(COALESCE(p.official_url, '') FROM '^[a-zA-Z]+://([^/:?#]+)')), '^www\.', '');
    IF host_of IS DISTINCT FROM f->>'host' THEN
      RAISE NOTICE 'fix %: official page host % is not %, skipped', f->>'key', host_of, f->>'host';
      CONTINUE;
    END IF;
    retired_monitors := '[]'::jsonb;
    retired_facts := '[]'::jsonb;

    IF f->>'kind' = 'retire_duplicate' THEN
      keep := (f->>'keep')::uuid;
      IF NOT EXISTS (SELECT 1 FROM programs WHERE id = keep AND is_active) THEN
        RAISE NOTICE 'fix %: the kept programme % is not shown, nothing retired', f->>'key', keep;
        CONTINUE;
      END IF;
      -- The guard of pipeline.rs retire_as_duplicate, plus a held row (not
      -- shown, no retirement): never over a manual (or any other) retirement.
      IF NOT (p.is_active OR p.retirement_reason IS NULL
              OR p.retirement_reason IN ('expired', 'source_removed', 'duplicate')) THEN
        RAISE NOTICE 'fix %: retired as %, left as it is', f->>'key', p.retirement_reason;
        CONTINUE;
      END IF;
      -- No longer watched, nothing left to review. User rows stay on it.
      WITH r AS (
        UPDATE program_source_monitors
        SET verification_state = 'retired', last_error = f->>'note', updated_at = now()
        WHERE program_id = p.id AND verification_state <> 'retired'
        RETURNING candidate_id)
      SELECT COALESCE(jsonb_agg(candidate_id), '[]'::jsonb) INTO retired_monitors FROM r;
      UPDATE program_source_holds
      SET resolved_at = now(), resolution = 'retired', resolution_note = f->>'note'
      WHERE program_id = p.id AND resolved_at IS NULL;
      UPDATE programs
      SET is_active = false,
          retired_at = COALESCE(retired_at, now()),
          retirement_reason = 'duplicate',
          source_health = CASE WHEN source_type = 'corporate_official' THEN 'retired' ELSE source_health END,
          normalized_payload = COALESCE(normalized_payload, '{}'::jsonb)
              || jsonb_build_object('duplicate_of', keep::text, 'retirement_note', f->>'note'),
          updated_at = now()
      WHERE id = p.id;
      INSERT INTO corporate_audit_fix_backup (fix_key, program_id, before, after)
      SELECT k, p.id, to_jsonb(p) - 'search_tsv',
             jsonb_build_object('is_active', n.is_active, 'retirement_reason', n.retirement_reason,
                                'duplicate_of', keep, 'monitors_retired', retired_monitors,
                                'evidence', f->'evidence')
      FROM programs n WHERE n.id = p.id;
      CONTINUE;
    END IF;

    -- edit, canva, hide: the shown text is ours (curated);
    -- copied text elsewhere goes.
    v_domain := NULL;
    new_candidate := NULL;
    UPDATE programs
    SET title = COALESCE(f->>'title', title),
        summary = f->>'summary',
        normalized_payload = (CASE WHEN f ? 'conditions'
            THEN COALESCE(normalized_payload, '{}'::jsonb) || jsonb_build_object('conditions', f->>'conditions')
            ELSE COALESCE(normalized_payload, '{}'::jsonb) - 'conditions' END)
            || jsonb_build_object('display', 'curated'),
        eligibility_condition = CASE WHEN f ? 'eligibility' THEN f->>'eligibility'
            WHEN eligibility_condition LIKE '%원문%' THEN NULL ELSE eligibility_condition END,
        application_method = CASE WHEN application_method LIKE '%원문%' THEN NULL ELSE application_method END,
        submission_documents = CASE WHEN submission_documents LIKE '%원문%' THEN NULL ELSE submission_documents END,
        screening_method = CASE WHEN screening_method LIKE '%원문%' THEN NULL ELSE screening_method END,
        application_steps = CASE WHEN application_steps::text LIKE '%원문%' THEN NULL ELSE application_steps END,
        updated_at = now()
    WHERE id = p.id;

    IF f->>'kind' = 'hide' THEN
      -- The admin unpublish (an operator hold automation never reverses),
      -- and the page is no longer watched.
      WITH r AS (
        UPDATE program_source_monitors
        SET verification_state = 'retired', last_error = f->>'note', updated_at = now()
        WHERE program_id = p.id AND verification_state <> 'retired'
        RETURNING candidate_id)
      SELECT COALESCE(jsonb_agg(candidate_id), '[]'::jsonb) INTO retired_monitors FROM r;
      UPDATE program_source_holds
      SET resolved_at = now(), resolution = 'retired', resolution_note = f->>'note'
      WHERE program_id = p.id AND resolved_at IS NULL;
      UPDATE programs
      SET is_active = false, program_status = 'closed',
          retired_at = CASE WHEN p.is_active OR retired_at IS NULL THEN now() ELSE retired_at END,
          retirement_reason = 'manual',
          source_health = CASE WHEN EXISTS (SELECT 1 FROM program_source_monitors m
                                            WHERE m.program_id = p.id AND m.verification_state <> 'retired')
                               THEN source_health ELSE 'retired' END,
          normalized_payload = normalized_payload || jsonb_build_object('retirement_note', f->>'note'),
          updated_at = now()
      WHERE id = p.id;

    ELSIF f->>'kind' = 'canva' THEN
      SELECT array_agg(m.candidate_id), min(c.domain_id::text)::uuid
        INTO old_candidates, v_domain
      FROM program_source_monitors m
      JOIN benefit_source_candidates c ON c.id = m.candidate_id
      JOIN benefit_source_domains d ON d.id = c.domain_id
      WHERE m.program_id = p.id AND m.verification_state <> 'retired'
        AND regexp_replace(lower(d.domain), '^www\.', '') = 'canva.com';
      -- Watch the new page instead of the old one; the hold is what the
      -- admin source review resolves to show it again.
      IF v_domain IS NOT NULL THEN
        INSERT INTO benefit_source_candidates (domain_id, url, canonical_url, discovered_via, status, candidate_kind,
                                               next_check_at, recheck_interval_seconds)
        VALUES (v_domain, f->>'official_url', f->>'official_url', 'manual', 'verification_due', 'detail', now(), 86400)
        ON CONFLICT (canonical_url) DO UPDATE SET last_discovered_at = now()
        RETURNING id INTO new_candidate;
        INSERT INTO benefit_candidate_brands (candidate_id, brand_id)
        SELECT DISTINCT new_candidate, cb.brand_id FROM benefit_candidate_brands cb
        WHERE cb.candidate_id = ANY (old_candidates)
        ON CONFLICT DO NOTHING;
        WITH r AS (
          UPDATE program_source_monitors
          SET verification_state = 'retired', last_error = 'replaced by Canva for Campus (2026-12-09)', updated_at = now()
          WHERE program_id = p.id AND candidate_id <> new_candidate AND verification_state <> 'retired'
          RETURNING candidate_id)
        SELECT COALESCE(jsonb_agg(candidate_id), '[]'::jsonb) INTO retired_monitors FROM r;
        UPDATE program_source_holds
        SET resolved_at = now(), resolution = 'retired',
            resolution_note = 'Canva for Education replaced by Canva for Campus (2026-12-09)'
        WHERE program_id = p.id AND candidate_id <> new_candidate AND resolved_at IS NULL;
        INSERT INTO program_source_monitors (program_id, candidate_id, verification_state, verified_at,
                                             review_due_at, verification_mode)
        VALUES (p.id, new_candidate, 'review_due', now(), now(), 'evidence_auto')
        ON CONFLICT DO NOTHING;
        INSERT INTO program_source_holds (program_id, candidate_id, hold_reason, previous_is_active,
                                          previous_program_status)
        SELECT p.id, new_candidate, 'curated_review', true,
               CASE WHEN p.program_status IN ('closed', 'review_required') THEN 'always_open' ELSE p.program_status END
        ON CONFLICT (program_id, candidate_id) WHERE resolved_at IS NULL
        DO UPDATE SET hold_reason = 'curated_review';
        -- Its first facts: the evidence pass finds none and queues the page
        -- for fresh extraction, whose verified quotes a curated row takes as
        -- evidence while staying held (publish.rs hold_curated_for_review).
        INSERT INTO corporate_evidence_targets (candidate_id, next_check_at)
        VALUES (new_candidate, now())
        ON CONFLICT (candidate_id) DO UPDATE SET next_check_at = now();
      ELSE
        RAISE NOTICE 'fix %: no canva.com source domain on the programme, the new page is not watched', f->>'key';
      END IF;
      -- The Education quotes are no evidence for the new offer.
      WITH r AS (
        UPDATE corporate_offer_facts
        SET status = 'retired', last_outcome = 'superseded_by_reextract', updated_at = now()
        WHERE program_id = p.id AND status <> 'retired'
        RETURNING quote_key)
      SELECT COALESCE(jsonb_agg(quote_key), '[]'::jsonb) INTO retired_facts FROM r;
      UPDATE programs
      SET official_url = f->>'official_url',
          admin_official_url = f->>'official_url',
          is_active = false, program_status = 'review_required',
          source_health = CASE WHEN v_domain IS NULL THEN source_health ELSE 'review_due' END,
          source_review_due_at = now(),
          updated_at = now()
      WHERE id = p.id;
    END IF;

    INSERT INTO corporate_audit_fix_backup (fix_key, program_id, before, after)
    SELECT k, p.id, to_jsonb(p) - 'search_tsv',
           jsonb_build_object('title', n.title, 'summary', n.summary, 'conditions', n.normalized_payload->'conditions',
                              'official_url', n.official_url, 'is_active', n.is_active,
                              'retirement_reason', n.retirement_reason,
                              'monitors_retired', retired_monitors, 'facts_retired', retired_facts,
                              'evidence', f->'evidence')
    FROM programs n WHERE n.id = p.id;
  END LOOP;
END
$fix$;
