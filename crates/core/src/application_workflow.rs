//! Interpret the retained API's application-method field, never page structure.
//! A contact mention or a portal URL is not proof of an application channel.
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Channel {
    pub id: &'static str,
    pub label: &'static str,
    /// Wire compatibility only, always `[]`. App bundles shipped before the
    /// 2026-11 copy cleanup render `channel.instructions.map(…)` and crash
    /// without the field. Drop it once that OTA has reached every install and
    /// no older runtime is served (pinned by
    /// `channels_still_send_an_empty_instructions_list`).
    pub instructions: [&'static str; 0],
    pub evidence: String,
}
#[derive(Clone, Debug, Serialize)]
pub struct Workflow {
    pub version: u8,
    pub channels: Vec<Channel>,
    pub needs_confirmation: bool,
    pub no_application_required: bool,
    pub method_text: Option<String>,
}
/// A channel and its label. The method field says how to apply; steps that read
/// the same for every programme ("신청 메뉴를 찾아주세요") are not said.
fn channel(id: &'static str, evidence: String) -> Channel {
    let label = match id {
        "online" => "온라인 접수",
        "mobile" => "기관 앱 접수",
        "visit" => "방문 접수",
        "postal" => "우편 접수",
        "email" => "이메일 접수",
        "phone" => "전화 접수",
        "fax" => "팩스 접수",
        "not_required" => "별도 신청 없음",
        _ => "접수 방식 확인",
    };
    Channel {
        id,
        label,
        instructions: [],
        evidence,
    }
}
fn compact(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}
fn enumerated(token: &str) -> Option<&'static str> {
    match compact(token).as_str() {
        "정부24온라인신청"
        | "기타온라인신청"
        | "온라인신청"
        | "온라인"
        | "인터넷"
        | "인터넷신청" => Some("online"),
        "방문" | "방문신청" | "방문접수" => Some("visit"),
        "우편" | "우편신청" | "우편접수" => Some("postal"),
        "이메일" | "전자우편" | "e-mail" | "email" => Some("email"),
        "전화" | "전화신청" | "전화접수" => Some("phone"),
        "팩스" | "fax" => Some("fax"),
        "모바일" | "모바일앱" | "앱" | "앱신청" => Some("mobile"),
        "신청불필요" | "별도신청없음" => Some("not_required"),
        // "직접입력" is an upstream field placeholder, not a user workflow.
        "직접입력" | "기타" | "해당없음" | "-" | "" => Some("unknown"),
        _ => None,
    }
}
fn negated(text: &str, marker: &str) -> bool {
    text.match_indices(marker).any(|(at, _)| {
        let after: String = text[at + marker.len()..].chars().take(10).collect();
        [
            "불가",
            "불가능",
            "불허",
            "미접수",
            "받지",
            "안됨",
            "안되",
            "않",
            "제외",
            "없이",
            "불필요",
            "중단",
            "불인정",
            "아님",
            "아니",
        ]
        .iter()
        .any(|word| after.contains(word))
    })
}
/// The words that name a channel where a notice says how to apply, longest
/// first within one channel.
const CHANNEL_WORDS: &[(&str, &str)] = &[
    ("online", "온라인"),
    ("online", "인터넷"),
    ("online", "홈페이지"),
    ("online", "누리집"),
    ("online", "웹사이트"),
    ("online", "사이트"),
    ("visit", "방문"),
    ("visit", "현장"),
    ("email", "전자우편"),
    ("email", "전자 우편"),
    ("email", "이메일"),
    ("email", "e-mail"),
    ("email", "email"),
    ("email", "메일"),
    ("postal", "등기우편"),
    ("postal", "우편"),
    ("phone", "전화"),
    ("phone", "유선"),
    ("fax", "팩스"),
    ("fax", "fax"),
    ("mobile", "모바일앱"),
    ("mobile", "모바일"),
    ("mobile", "앱"),
];
/// What may stand between channels, and between a channel and the act
/// ("방문하거나 우편, 팩스로 신청").
const JOINING: &[&str] = &[
    "이용하여",
    "활용하여",
    "접속하여",
    "통해서",
    "통하여",
    "하거나",
    "또는",
    "혹은",
    "이용",
    "활용",
    "접속",
    "통해",
    "통한",
    "직접",
    "하여",
    "에서",
    "으로",
    "이나",
    "및",
    "해",
    "로",
    "을",
    "를",
    "나",
    "와",
    "과",
    "에",
    "후",
    "등",
    ",",
    "/",
    "·",
    "ㆍ",
    "∙",
    "・",
    "&",
    "+",
];
const ACTS: &[&str] = &["신청", "접수", "제출"];

/// A channel word, web address or e-mail address `text` starts with.
fn channel_word(text: &str) -> Option<(&'static str, usize)> {
    let address = text
        .find(|c: char| !c.is_ascii_graphic() || "()[]<>,".contains(c))
        .unwrap_or(text.len());
    let head = text[..address].to_ascii_lowercase();
    if head.starts_with("http://") || head.starts_with("https://") || head.starts_with("www.") {
        return Some(("online", address));
    }
    if head.split_once('@').is_some_and(|(name, host)| {
        !name.is_empty() && host.contains('.') && !name.contains(['/', ':'])
    }) {
        return Some(("email", address));
    }
    CHANNEL_WORDS.iter().find_map(|(id, word)| {
        text.get(..word.len())
            .filter(|head| head.eq_ignore_ascii_case(word))
            .map(|_| (*id, word.len()))
    })
}

/// The text right after an act or a label takes it back ("불가", ": 해당없음").
fn taken_back(after: &str) -> bool {
    let near: String = after
        .chars()
        .filter(|c| !c.is_whitespace())
        .take(12)
        .collect();
    let near = near.trim_start_matches([')', ']', ':', '：', '-']);
    let near = ["은", "는", "이", "가"]
        .iter()
        .find_map(|particle| near.strip_prefix(particle))
        .unwrap_or(near);
    [
        "불가",
        "불허",
        "안됨",
        "안되",
        "안함",
        "받지",
        "않",
        "없",
        "불필요",
        "필요없",
        "필요하지",
        "제외",
        "중단",
        "미접수",
        "아님",
        "해당없음",
        "문의",
    ]
    .iter()
    .any(|no| near.starts_with(no))
}

/// The application form counts as the act only when it is handed in:
/// "온라인 신청서 작성", not "홈페이지 신청서 다운로드" or "방문 신청 서류".
fn is_act(after: &str) -> bool {
    let after = after.trim_start();
    if after.starts_with("서류") || after.starts_with("서식") {
        return false;
    }
    let Some(rest) = after.strip_prefix('서') else {
        return true;
    };
    let rest = rest
        .trim_start()
        .trim_start_matches(['를', '을'])
        .trim_start();
    ["작성", "제출", "접수", "입력", "등록"]
        .iter()
        .any(|act| rest.starts_with(act))
}

/// The channels `text` says one applies through, each with the clause that
/// says so. A channel word counts only as part of the act ("우편 또는
/// 이메일로 접수"), as the label of a list entry ("(온라인) …", "방문 : …"),
/// or as the value of a method label ("신청방법: 방문, 우편"). A phone or
/// fax number, an enquiry and a later visit are none of these.
fn stated_channels(text: &str) -> Vec<(&'static str, String)> {
    let mut found: Vec<(&'static str, String)> = Vec::new();
    for line in text.split([
        '\n', '\r', ';', '○', '❍', '◦', '●', '▪', '•', '※', '■', '□', '→', '⇒', '▶', '▷',
    ]) {
        let mut add = |ids: &[&'static str]| {
            for id in ids {
                if !found.iter().any(|(known, _)| known == id) {
                    found.push((id, line.trim().chars().take(500).collect()));
                }
            }
        };
        // "주민센터를 방문하거나 상담센터에 전화로 신청": the first channel shares
        // the act of the second.
        let mut alternative: Option<(Vec<&'static str>, usize)> = None;
        let mut at = 0;
        while let Some(first) = line[at..].chars().next() {
            let before = line[..at].trim_end();
            let inside_word = before.ends_with("가정")
                || (line[at..].starts_with('앱')
                    && line[..at]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_alphanumeric));
            if inside_word || channel_word(&line[at..]).is_none() {
                at += first.len_utf8();
                continue;
            }
            // The run of channels that starts here.
            let (mut end, mut ids, mut plain) = (at, Vec::new(), true);
            let mut last_join = "";
            loop {
                let rest = &line[end..];
                if let Some((id, len)) = channel_word(rest) {
                    ids.push(id);
                    last_join = "";
                    end += len;
                } else if let Some(word) = JOINING.iter().find(|w| rest.starts_with(**w)) {
                    plain &= matches!(*word, "," | "/" | "·" | "ㆍ" | "∙" | "・" | "및" | "또는");
                    last_join = word;
                    end += word.len();
                } else if let Some(c) = rest.chars().next().filter(|c| c.is_whitespace()) {
                    end += c.len_utf8();
                } else if let Some(close) = rest.strip_prefix('(').and_then(|r| r.find(')')) {
                    // "온라인(이메일) 신청" is a mail, not a web form. A bracket
                    // that ends the run is read on its own below.
                    let after = rest[close + 2..].trim_start();
                    let goes_on = ACTS.iter().any(|act| after.starts_with(act))
                        || channel_word(after).is_some()
                        || JOINING.iter().any(|word| after.starts_with(word));
                    if !goes_on {
                        break;
                    }
                    let inner = &rest[1..close + 1];
                    if ids.last() == Some(&"online")
                        && inner
                            .char_indices()
                            .any(|(i, _)| matches!(channel_word(&inner[i..]), Some(("email", _))))
                    {
                        ids.pop();
                        ids.push("email");
                    }
                    end += close + 2;
                } else {
                    break;
                }
            }
            let rest = &line[end..];
            let label_only = |ids: &[&str]| {
                plain
                    && ids
                        .iter()
                        .any(|id| matches!(*id, "online" | "visit" | "postal"))
                    && !["홈페이지", "누리집", "웹사이트", "사이트", "http", "www."]
                        .iter()
                        .any(|site| line[at..end].contains(site))
            };
            let starts = before
                .trim_start_matches(|c: char| {
                    c.is_whitespace() || c.is_ascii_digit() || "-*·ㆍ.)([<【□".contains(c)
                })
                .is_empty();
            let method = ["방법", "방식"].iter().any(|kind| {
                before
                    .trim_end_matches([':', '：', ')', ']', ' '])
                    .strip_suffix(kind)
                    .is_some_and(|b| ACTS.iter().any(|act| b.trim_end().ends_with(act)))
            });
            if let Some(act) = ACTS.iter().find(|act| rest.starts_with(**act)) {
                let after = &rest[act.len()..];
                if is_act(after) && !taken_back(after) {
                    if let Some((earlier, _)) = alternative.take().filter(|(_, from)| {
                        let between = &line[*from..at];
                        between.chars().count() <= 25
                            && !between.contains(['.', ',', ':', '/'])
                            && !between.contains("문의")
                    }) {
                        add(&earlier);
                    }
                    add(&ids);
                }
                end += act.len();
            } else if starts
                && label_only(&ids)
                && rest.starts_with([')', ']', '>', '】', ':', '：'])
            {
                if !taken_back(rest) {
                    add(&ids);
                }
            } else if method && plain && (rest.is_empty() || rest.starts_with('(')) {
                add(&ids);
            } else if ["하거나", "또는", "혹은", "및", "이나"].contains(&last_join) {
                alternative = Some((ids, end));
            }
            at = end;
        }
    }
    found
}

/// The notice's own words deny an application by the applicant ("개인 신청
/// 불필요", "별도 신청절차 없음").
fn denies_application(text: &str) -> bool {
    let text = compact(text);
    text.match_indices("신청").any(|(at, word)| {
        let near: String = text[at + word.len()..].chars().take(8).collect();
        ["불필요", "없", "필요하지", "불요"]
            .iter()
            .any(|no| near.contains(no))
    }) || text.contains("자동신청")
}

/// The channels of the source's method field and of the notice's own method
/// text together. A code list is filled in by hand beside the text, and the
/// two disagree in both directions: a channel either of them states is
/// shown. "No application" holds only while the text describes none.
pub fn classify_stated(method: Option<&str>, text: Option<&str>) -> Workflow {
    let mut result = classify(method);
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return result;
    };
    if result.no_application_required && denies_application(text) {
        return result;
    }
    let stated: Vec<(&'static str, String)> = if enumerated_only(text) {
        classify(Some(text))
            .channels
            .into_iter()
            .filter(|c| !matches!(c.id, "unknown" | "not_required"))
            .map(|c| (c.id, c.evidence))
            .collect()
    } else {
        stated_channels(text)
    };
    let new: Vec<Channel> = stated
        .into_iter()
        .filter(|(id, _)| !result.channels.iter().any(|c| c.id == *id))
        .map(|(id, evidence)| channel(id, evidence))
        .collect();
    if new.is_empty() {
        return result;
    }
    if result.no_application_required {
        result.channels = vec![channel(
            "unknown",
            "별도 신청 여부가 다른 안내와 함께 기재되어 있어요.".into(),
        )];
        result.no_application_required = false;
    } else if result.channels.iter().all(|c| c.id == "unknown") {
        result.channels.clear();
    }
    // The channel to act on first, the open question last.
    let open = result.channels.iter().position(|c| c.id == "unknown");
    let at = open.unwrap_or(result.channels.len());
    result.channels.splice(at..at, new);
    result.needs_confirmation = true;
    result
}

/// The method field split at its list separators.
fn method_pieces(method: &str) -> Vec<String> {
    method
        .replace("\\r", "\n")
        .replace("<br>", "\n")
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .split(['|', ',', ';', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
/// The field is only a list of channel codes ("기타 온라인신청||방문신청",
/// "방문, 인터넷"), with no procedure text.
pub fn enumerated_only(method: &str) -> bool {
    let pieces = method_pieces(method);
    pieces.iter().all(|s| enumerated(s).is_some())
}
impl Workflow {
    /// An application step on the web may exist: an application is needed
    /// and the method names an online channel or none at all (unknown). The
    /// API offers an application link only then, and the worker derives one
    /// only then; a visit/post/phone/fax/e-mail/app-only programme has none.
    pub fn accepts_online(&self) -> bool {
        !self.no_application_required
            && self
                .channels
                .iter()
                .any(|c| matches!(c.id, "online" | "unknown"))
    }
}

pub fn classify(method: Option<&str>) -> Workflow {
    let method = method.map(str::trim).filter(|s| !s.is_empty());
    let mut result = Workflow {
        version: 1,
        channels: vec![],
        needs_confirmation: false,
        no_application_required: false,
        method_text: method.map(str::to_owned),
    };
    let Some(method) = method else {
        result.channels.push(channel("unknown", String::new()));
        result.needs_confirmation = true;
        return result;
    };
    // "신청(청년센터 누리집) > 접수 및 승인 > 사진관 방문" describes
    // fulfilment after approval. A later visit is not an intake option.
    let compact_method = compact(method);
    if let Some((first, tail)) = compact_method.split_once('>') {
        if let Some(site) = first
            .strip_prefix("신청(")
            .and_then(|s| s.strip_suffix("누리집)"))
        {
            if !site.is_empty()
                && site.chars().count() <= 40
                && site.chars().all(char::is_alphanumeric)
                && !negated(first, "신청")
                && tail.starts_with("접수및승인")
                && !negated(tail, "접수및승인")
                && ![
                    "방문신청",
                    "방문접수",
                    "또는",
                    "대리신청",
                    "신청불가",
                    "신청불필요",
                ]
                .iter()
                .any(|w| compact_method.contains(w))
            {
                result.channels.push(channel(
                    "online",
                    method
                        .split('>')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                ));
                result.needs_confirmation = true;
                return result;
            }
        }
    }
    let pieces = method_pieces(method);
    let exact = pieces.iter().all(|s| enumerated(s).is_some());
    let mut add = |id, evidence: &str| {
        if !result.channels.iter().any(|c| c.id == id) {
            result
                .channels
                .push(channel(id, evidence.chars().take(500).collect()));
        }
    };
    if exact {
        for piece in &pieces {
            add(enumerated(piece).unwrap_or("unknown"), piece);
        }
    } else {
        for piece in &pieces {
            let text = compact(piece);
            if let Some(id) = enumerated(piece) {
                add(id, piece);
                continue;
            }
            let none = [
                "신청불필요",
                "별도신청절차없",
                "별도신청없이",
                "별도신청절차없이",
            ];
            if none
                .iter()
                .any(|word| text.contains(word) && !negated(&text, word))
            {
                add("not_required", piece);
            }
            let action = ["신청", "접수", "제출"]
                .iter()
                .any(|word| text.contains(word));
            let contact_only = text.contains("문의")
                && !text.contains("신청방법")
                && !text.contains("접수방법")
                && !text.contains("접수처");
            for (id, markers) in [
                ("email", &["이메일", "전자우편", "e-mail", "email"][..]),
                ("visit", &["방문", "현장접수"][..]),
                ("postal", &["우편"][..]),
                ("phone", &["전화", "유선"][..]),
                ("fax", &["팩스", "fax"][..]),
                ("mobile", &["모바일", "앱에서", "앱신청", "앱접수"][..]),
                (
                    "online",
                    &["온라인", "인터넷", "홈페이지에서신청", "홈페이지신청"][..],
                ),
            ] {
                // Email described as "온라인 접수(이메일...)" is not a web form.
                if id == "online"
                    && ["이메일", "e-mail", "email", "전자우편"]
                        .iter()
                        .any(|s| text.contains(s))
                {
                    continue;
                }
                if id == "postal" && text.contains("전자우편") {
                    continue;
                }
                let listed_channel = ["신청방법", "접수방법"]
                    .iter()
                    .any(|heading| method.contains(heading))
                    && markers.iter().any(|marker| {
                        let start = text.trim_start_matches(['-', '*', '○', '·', '•']);
                        start.starts_with(&format!("{marker}:"))
                            || start.starts_with(&format!("{marker}："))
                    });
                if (action || listed_channel)
                    && !contact_only
                    && markers
                        .iter()
                        .any(|m| text.contains(m) && !negated(&text, m))
                {
                    add(id, piece);
                }
            }
        }
        result.needs_confirmation = true;
    }
    if result.channels.is_empty() {
        result
            .channels
            .push(channel("unknown", method.chars().take(500).collect()));
    }
    let has_none = result.channels.iter().any(|c| c.id == "not_required");
    if has_none && result.channels.len() > 1 {
        // Contradictory alternatives must never suppress an actual application.
        result.channels.retain(|c| c.id != "not_required");
        result.needs_confirmation = true;
        if !result.channels.iter().any(|c| c.id == "unknown") {
            result.channels.push(channel(
                "unknown",
                "별도 신청 여부가 다른 안내와 함께 기재되어 있어요.".into(),
            ));
        }
    }
    result.no_application_required =
        result.channels.len() == 1 && result.channels[0].id == "not_required";
    result.needs_confirmation |= result.channels.iter().any(|c| c.id == "unknown");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_visit_after_approval_does_not_turn_a_portal_intake_into_walk_in() {
        assert_eq!(
            ids("신청(청년센터 누리집) > 접수 및 승인(청년센터) > 대여(3박 4일, 청년센터 방문)"),
            vec!["online"]
        );
        assert_eq!(
            ids("신청(지원센터 누리집) > 접수 및 승인 > 촬영일에 사진관 방문"),
            vec!["online"]
        );
        for text in [
            "신청(누리집) > 방문접수",
            "신청(센터 누리집) > 접수 및 승인 불가",
            "신청(센터 누리집) > 접수 및 승인 또는 방문신청",
            "누리집 공고 확인 후 방문신청",
        ] {
            assert!(!ids(text).contains(&"online"));
        }
    }
    fn both(code: &str, text: &str) -> Vec<&'static str> {
        classify_stated(Some(code), Some(text))
            .channels
            .iter()
            .map(|c| c.id)
            .collect()
    }
    /// Production rows (2026-12-24) whose code list and text disagree.
    #[test]
    fn a_channel_the_text_states_is_shown_beside_the_codes() {
        for (code, text, want) in [
            (
                "방문신청",
                "○ 온라인 신청\r\n - 정부24 : http://www.gov.kr\r\n○ 방문 신청\r\n - 주민센터 : 주소지 관할 읍면동 주민센터에 방문 신청",
                vec!["visit", "online"],
            ),
            (
                "방문신청",
                "○ 신청방법: 방문, 이메일 신청\n - 방문: 해남군청 미래공동체과 청년팀\n - 이메일: a@korea.kr",
                vec!["visit", "email"],
            ),
            ("기타 온라인신청", "경기도상인연합회 이메일, 방문, 우편접수", vec!["online", "email", "visit", "postal"]),
            ("직접입력", "시군구청에 방문하거나 보건복지상담센터(129)에 전화로 신청", vec!["visit", "phone"]),
            ("직접입력", "신청 방식: 방문, 우편(전남 나주시 문화로 227), 팩스(061-804-4529)", vec!["visit", "postal", "fax"]),
            ("방문신청||직접입력", "읍면동 주민센터에 방문하거나 우편, 팩스로 신청", vec!["visit", "postal", "fax", "unknown"]),
            // A mail called online is a mail.
            ("방문신청", "방문 또는 온라인(이메일) 신청", vec!["visit", "email"]),
        ] {
            assert_eq!(both(code, text), want, "{text}");
            assert!(classify_stated(Some(code), Some(text)).needs_confirmation);
        }
        // 온통청년 keeps one text for both.
        let own = "기금 e든든 사이트(enhuf.molit.go.kr) 및 은행 영업점에 방문하여 신청접수";
        assert_eq!(both(own, own), vec!["visit", "online"]);
    }
    #[test]
    fn contacts_later_visits_and_denials_add_no_channel() {
        for (code, text) in [
            (
                "방문신청",
                "주민센터 방문 신청 후 전화 : 02-120, 팩스 : 02-121 문의",
            ),
            ("기타 온라인신청", "온라인 신청 → 승인 → 방문 수령"),
            ("방문신청", "방문 신청(우편 신청 불가)"),
            ("방문신청", "홈페이지에서 신청서 다운로드 후 방문 제출"),
            (
                "방문신청",
                "- 온라인 신청: 해당없음\n- 방문신청 : 읍면 사무소",
            ),
            ("방문신청", "가정방문 신청"),
            ("방문신청", "신청 문의는 이메일 또는 전화"),
        ] {
            let base: Vec<_> = classify(Some(code)).channels.iter().map(|c| c.id).collect();
            assert_eq!(both(code, text), base, "{text}");
        }
    }
    #[test]
    fn no_application_holds_only_while_the_text_describes_none() {
        let open = classify_stated(
            Some("신청불필요"),
            Some("○ 방문 신청\n - 주민센터 : 각 읍면동 축산계 방문"),
        );
        assert!(!open.no_application_required);
        assert_eq!(open.channels[0].id, "visit");
        assert_eq!(open.channels[1].id, "unknown");
        for text in [
            "○ 개인 신청불필요\n - 학교에서 지원센터 누리집으로 신청",
            "별도의 온라인, 방문신청 필요 없음",
            "해당없음",
        ] {
            assert!(
                classify_stated(Some("신청불필요"), Some(text)).no_application_required,
                "{text}"
            );
        }
    }
    fn ids(text: &str) -> Vec<&'static str> {
        classify(Some(text)).channels.iter().map(|c| c.id).collect()
    }
    #[test]
    fn only_online_or_unknown_methods_accept_a_web_step() {
        // Production method texts (2026-10-31 sample).
        for online in [
            "정부24온라인신청||방문신청",
            "기타 온라인신청",
            "방문, 인터넷",
            "청년몽땅정보통(youth.seoul.go.kr) 온라인",
            "직접입력",
            "",
        ] {
            assert!(classify(Some(online)).accepts_online(), "{online}");
        }
        assert!(classify(None).accepts_online());
        for offline in [
            "방문신청",
            "방문, 전화",
            "전화",
            "방문, 우편",
            "방문, E-mail",
            "신청불필요",
            "모바일",
        ] {
            assert!(!classify(Some(offline)).accepts_online(), "{offline}");
        }
    }

    #[test]
    fn source_enums_are_not_web_form_assumptions() {
        assert_eq!(ids("정부24온라인신청||방문신청"), vec!["online", "visit"]);
        assert_eq!(ids("방문, E-mail"), vec!["visit", "email"]);
        assert_eq!(ids("직접입력"), vec!["unknown"]);
        assert_eq!(ids("해당 없음"), vec!["unknown"]);
        assert!(classify(Some("신청불필요")).no_application_required);
        assert!(!classify(Some("신청불필요||방문신청")).no_application_required);
        assert_eq!(ids("인터넷, 모바일"), vec!["online", "mobile"]);
    }
    #[test]
    fn contacts_negations_and_mail_are_not_online_applications() {
        assert_eq!(ids("○ 신청방법\n- 방문: 청년라운지 이스트 및 웨스트\n- 온라인: 홈페이지 > 네이버폼 제출"),vec!["visit","online"]);
        assert_eq!(
            ids("○ 신청방법\n- 방문: 접수 불가\n- 온라인: 홈페이지에서 신청"),
            vec!["online"]
        );
        assert_eq!(ids("신청 문의는 이메일 또는 전화"), vec!["unknown"]);
        assert_eq!(ids("온라인 신청 불가, 방문신청"), vec!["visit"]);
        assert_eq!(
            ids("온라인 접수(이메일 test@example.org) 제출"),
            vec!["email"]
        );
        assert_eq!(ids("방문 없이 온라인 신청"), vec!["online"]);
        assert_eq!(ids("우편 접수는 받지 않습니다"), vec!["unknown"]);
        assert_eq!(ids("전자우편 제출"), vec!["email"]);
        assert_eq!(ids("전자 우편 접수(newstart@nosa.or.kr)"), vec!["email"]);
        assert_eq!(ids("별도 신청 절차 없이 참여 가능"), vec!["not_required"]);
        assert_eq!(ids("https://provider.example.org/apply"), vec!["unknown"]);
        assert_eq!(ids("신청서를 제출하면 자동 지급"), vec!["unknown"]);
        assert_eq!(ids("신청 불필요가 아님"), vec!["unknown"]);
    }
    #[test]
    fn channels_still_send_an_empty_instructions_list() {
        // Older app bundles read `channel.instructions`; the key must stay.
        for channel in classify(Some("온라인 또는 방문 신청")).channels {
            let wire = serde_json::to_value(&channel).unwrap();
            assert_eq!(wire["instructions"], serde_json::json!([]), "{wire}");
        }
    }
    #[test]
    fn channels_preserve_evidence_and_do_not_grant_submission() {
        let flow = classify(Some("이메일 또는 방문 신청"));
        assert_eq!(flow.channels.len(), 2);
        assert!(flow.needs_confirmation);
        assert!(flow
            .channels
            .iter()
            .all(|c| c.evidence == "이메일 또는 방문 신청"));
        assert_eq!(classify(None).channels[0].id, "unknown");
    }
}
