//! A short reply can refine a *search*. Compose typed restrictions, never
//! concatenate old prompts, carry an action, or write a guessed profile.
use super::{args, goals, guard, run::RunContext, store};
use crate::{
    services::grounded_qa::{intent, text},
    AppState,
};
use mazimi_core::agent::{Plan, ProgramRef, SearchArgs, SearchAudience, ToolCall};

#[cfg(test)]
use intent::study::audience;
use intent::study::{level, search_scope, stage, without_nomination};
#[cfg(test)]
use mazimi_core::agent::{IntakeStage, StudyLevel};

/// Resolve *whole* words. Reuse the same particles, status phrases and
/// region aliases as a fresh search. Never split a campus or a district at
/// the name of a province, or accept a verb by stripping a command ending.
fn stem(word: &str) -> &str {
    let base = word
        .strip_suffix('만')
        .filter(|s| !s.is_empty())
        .unwrap_or(word);
    intent::STATUS_TAILS
        .iter()
        .copied()
        .chain(["이고요", "고요", "이구", "예요", "야", "요"])
        .filter_map(|ending| base.strip_suffix(ending))
        .filter(|s| !s.is_empty())
        .min_by_key(|s| s.len())
        .unwrap_or_else(|| text::stem(base))
}

fn study_word(word: &str) -> bool {
    // The ordinal itself must be licensed by an adjacent course in
    // study::course_semester. A bare first/second term is ambiguous.
    let word = word
        .strip_suffix("학기")
        .map(|s| s.trim_end_matches(|c: char| c.is_ascii_digit()))
        .unwrap_or(word);
    let noun = word.strip_suffix("과정").unwrap_or(word);
    mazimi_core::education::canonical_school_type(noun).is_some()
        || matches!(
            noun,
            "학부"
                | "학부생"
                | "학사"
                | "대학생"
                | "전문대생"
                | "석사"
                | "박사"
                | "석박"
                | "석박사"
                | "석박통합"
                | "석박사통합"
                | "박사통합"
                | "통합"
                | "고교생"
        )
}

fn framing(word: &str) -> bool {
    matches!(
        word,
        "나" | "저"
            | "내가"
            | "제가"
            | "나는"
            | "저는"
            | "그럼"
            | "그중"
            | "지금"
            | "현재"
            | "이번"
            | "다시"
            | "바꿔서"
            | "거주자"
            | "거주지"
            | "곳"
            | "거주중"
            | "지역"
            | "학생"
            | "수학"
            | "과정"
            | "신입생"
            | "입학"
            | "진학"
            | "예정"
            | "입학예정"
            | "진학예정"
            | "중"
            | "대상"
            | "조건"
            | "것"
            | "거"
            | "장학"
            | "장학금"
    )
}

/// Present-tense predicates and their auxiliary. An independent command,
/// past state or another topic cannot be consumed as an auxiliary.
fn declarative(word: &str, root: &str) -> bool {
    word.strip_prefix(root).is_some_and(|ending| {
        // The optional politeness particle changes register, not the
        // role of the predicate. Normalize it only on declarative roots.
        let ending = ending.strip_suffix('요').unwrap_or(ending);
        if root == "거주" && matches!(ending, "해" | "합니다" | "중") {
            return true;
        }
        let ending = if root == "거주" {
            ending.strip_prefix('하').unwrap_or(ending)
        } else {
            ending
        };
        matches!(ending, "" | "어" | "아" | "는" | "는데" | "고" | "습니다")
    })
}

fn criterion_word(word: &str, previous: Option<&str>) -> bool {
    declarative(word, "거주")
        || declarative(word, "살")
        || (previous.is_some_and(|p| p.ends_with('고') || p.ends_with('중'))
            && declarative(word, "있"))
}

fn direct_word(word: &str) -> bool {
    // Only noun or relative-clause forms are filters. An imperative
    // ("신청해") must reach the normal action/confirmation policy.
    let noun = ["할", "하는"]
        .iter()
        .find_map(|end| word.strip_suffix(end))
        .unwrap_or(word);
    let reference = word.strip_suffix('만').unwrap_or(word);
    matches!(noun, "신청" | "접수" | "지원")
        || matches!(reference, "걸로" | "거로" | "것으로")
        || matches!(
            word,
            "개인"
                | "온라인"
                | "본인"
                | "직접"
                | "바로"
                | "가능"
                | "가능한"
                | "수"
                | "있는"
                | "보고"
                | "싶어"
        )
}

/// Conflicting declarations require another reading. Last mention wins
/// only between turns or after an explicit correction.
fn agree<T: Copy + Eq>(slot: &mut Option<T>, value: T) -> Option<()> {
    if slot.is_some_and(|first| first != value) {
        return None;
    }
    *slot = Some(value);
    Some(())
}

#[derive(Default)]
struct Change {
    region: Option<&'static str>,
    from_region: Option<&'static str>,
    school: Option<SearchAudience>,
    enrollment: Option<&'static str>,
}

fn change(goal: &str) -> Option<Change> {
    if goal.chars().count() > 90 || guard::own_words(goal) != goal || goals::guarded(goal).is_some()
    {
        return None;
    }
    let (positive, negative) = intent::without_negated(&args::respace(goal));
    let school = search_scope(&positive, goal).or_else(|| {
        stage(&positive.split_whitespace().collect::<String>()).map(|intake| SearchAudience {
            intake: Some(intake),
            ..Default::default()
        })
    });
    let direct = school.is_some_and(|a| a.direct_only);
    let mut region = None;
    let mut enrollment = None;
    let mut had_study = false;
    let mut had_award = false;
    let words = intent::status_words(&text::words(&positive.replace(['·', 'ㆍ'], "")));
    let independent = direct && without_nomination(goal);
    // A replacement names a destination ("…로"). Keep its optional
    // source ("…에서") separate from the value being requested.
    let change_at = (1..words.len())
        .find(|&i| words[i - 1].ends_with('로') && guard::filter_change(&words[i..]));
    let mut words = &words[..change_at.unwrap_or(words.len())];
    let mut from_region = None;
    if change_at.is_some() && words.len() >= 2 {
        if let Some(source) = words[0].strip_suffix("에서") {
            from_region = Some(mazimi_core::canonical_region_code(source)?);
            words = &words[1..];
        }
    }
    for (i, word) in words.iter().enumerate() {
        let previous = i.checked_sub(1).map(|j| words[j].as_str());
        let root = stem(word);
        if let Some(code) = mazimi_core::canonical_region_code(root) {
            agree(&mut region, code)?;
        } else if let Some(status) = intent::status_of(word).or_else(|| intent::status_of(root)) {
            agree(&mut enrollment, status)?;
        } else if declarative(word, "다니") || declarative(word, "다녀") {
            agree(&mut enrollment, "enrolled")?;
        } else if study_word(root)
            || (root.ends_with("학기") && school.is_some_and(|s| s.semester.is_some()))
        {
            had_study = true;
        } else if framing(root)
            || framing(word)
            || intent::FRAME_WORDS.contains(&word.as_str())
            || criterion_word(word, previous)
        {
            had_award |= matches!(root, "장학금" | "장학");
        } else if independent
            && matches!(
                word.as_str(),
                "학교"
                    | "기관"
                    | "대학"
                    | "교내"
                    | "학과"
                    | "교수"
                    | "없이"
                    | "추천없이"
                    | "추천서없이"
                    | "선발없이"
            )
        {
            continue;
        } else if !direct || !(direct_word(word) || matches!(root, "개인" | "본인")) {
            return None;
        }
    }
    if (had_study && school.and_then(|a| a.level).is_none())
        || (had_award && school.is_none())
        || (region.is_none() && school.is_none() && enrollment.is_none())
        || (!negative.is_empty() && region.is_none() && school.and_then(|a| a.level).is_none())
    {
        return None;
    }
    Some(Change {
        region,
        from_region,
        school,
        enrollment,
    })
}

fn merge(mut last: SearchArgs, delta: Change) -> Option<SearchArgs> {
    if let Some(from) = delta.from_region {
        // Compare explicit constraints only. A saved profile default is not
        // a region asserted by this search. Never install or persist "from".
        if delta.region.is_none() || last.region.as_deref().is_some_and(|r| r != from) {
            return None;
        }
    }
    // No unrestricted second search for goals that never named a topic.
    if last.program_types.is_empty()
        && last.fields.is_empty()
        && last.keywords.is_empty()
        && last.study_focus.is_none()
    {
        return None;
    }
    if let Some(region) = delta.region {
        last.region = Some(region.to_owned());
        last.excluded_regions.retain(|r| r != region);
    }
    if let Some(status) = delta.enrollment {
        last.enrollment_status = Some(status.to_owned());
    }
    if let Some(next) = delta.school {
        let prev = last.audience.unwrap_or_default();
        // A new topic is a new search. Repeated topic words may express a
        // correction but cannot turn a non-award plan into an award query.
        if next.awards_only && !prev.awards_only && last.program_types.as_slice() != ["scholarship"]
        {
            return None;
        }
        // More detail within "graduate" keeps the stage. A different
        // degree is a new course and cannot inherit an admission stage.
        let stage_changed = next.level.zip(prev.level).is_some_and(|(a, b)| {
            use mazimi_core::agent::StudyLevel::Graduate;
            a.school_type() != b.school_type() || (a != b && a != Graduate && b != Graduate)
        });
        if stage_changed && delta.enrollment.is_none() {
            last.enrollment_status = None;
        }
        last.audience = Some(SearchAudience {
            level: next.level.or(prev.level),
            semester: next.semester.or_else(|| {
                let changed =
                    stage_changed || next.intake.zip(prev.intake).is_some_and(|(a, b)| a != b);
                (!changed).then_some(prev.semester).flatten()
            }),
            intake: next
                .intake
                .or(if stage_changed { None } else { prev.intake }),
            direct_only: next.direct_only || prev.direct_only,
            awards_only: prev.awards_only || last.program_types.as_slice() == ["scholarship"],
        });
    }
    if let Some(a) = last.audience {
        if a.awards_only {
            award_args(&mut last);
        }
    }
    Some(last)
}

fn award_args(s: &mut SearchArgs) {
    s.program_types = vec!["scholarship".into()];
    s.fields = vec!["education".into()];
    // The audience isn't a bag of positive keywords. In particular a
    // broad education row is not an alternative when there are no matches.
    s.keywords
        .retain(|k| level(k).is_none() && !framing(stem(k)) && !direct_word(stem(k)));
}

pub(super) fn bind(goal: &str, plan: &mut Plan) {
    let own = guard::own_words(goal);
    let (positive, _) = intent::without_negated(&own);
    let scope = search_scope(&positive, &own);
    let single = plan
        .steps
        .iter()
        .filter(|s| matches!(s, ToolCall::SearchBenefits(_)))
        .count()
        == 1;
    // A generic sweep adds saved deadlines from unrelated programmes.
    // Keep that second list only if the user actually asked for it.
    let scholarship = plan.steps.iter().any(|step| {
        matches!(step, ToolCall::SearchBenefits(a) if a.program_types.as_slice() == ["scholarship"])
    });
    if single
        && (scope.is_some() || scholarship)
        && !goals::adds_saved_deadlines(&crate::assistant_provider::cue_words(&own))
    {
        plan.steps
            .retain(|step| !matches!(step, ToolCall::Deadlines(_)));
    }
    for step in &mut plan.steps {
        if let ToolCall::SearchBenefits(s) = step {
            s.audience = scope.map(|mut a| {
                a.awards_only &=
                    single && s.study_focus.is_none() && s.fields.iter().all(|f| f == "education");
                a
            });
            if s.audience.is_some_and(|a| a.awards_only) {
                award_args(s);
            }
        }
    }
}

/// Follow-ups attached to the results of the same search (e.g. a check
/// for each hit) do not start a new topic. Carry only the original query.
/// Never select a result or copy a tool from that plan.
fn reusable_search(plan: &Plan) -> Option<&SearchArgs> {
    let [ToolCall::SearchBenefits(args), rest @ ..] = plan.steps.as_slice() else {
        return None;
    };
    rest.iter()
        .all(|step| match step {
            ToolCall::Deadlines(_) => true,
            ToolCall::CheckEligibility(a) => a.program == ProgramRef::Found,
            _ => false,
        })
        .then_some(args)
}

pub(super) async fn previous_search(
    app: &AppState,
    ctx: &RunContext,
) -> Result<Option<SearchArgs>, store::Error> {
    if ctx.scope.context.is_some() || !ctx.scope.selected.is_empty() {
        return Ok(None);
    }
    let Some(delta) = change(&ctx.goal) else {
        return Ok(None);
    };
    // The newest predecessor must be the completed read. Do not jump over
    // a cancellation, an unanswered turn, another topic, or a pending card.
    type Previous = (String, Option<serde_json::Value>, bool);
    let previous = sqlx::query_as::<_, Previous>(
        "SELECT r.status, r.plan, r.context_program_id IS NULL AND cardinality(r.selected_program_ids)=0
         FROM assistant_runs r JOIN assistant_runs cur
           ON r.conversation_id=cur.conversation_id AND r.user_id=cur.user_id
         WHERE cur.id=$1 AND cur.user_id=$2 AND cur.conversation_id=$3 AND r.created_at<cur.created_at
           AND r.created_at>=cur.created_at-interval '30 minutes'
         ORDER BY r.created_at DESC LIMIT 1",
    )
    .bind(ctx.run)
    .bind(ctx.user)
    .bind(ctx.conversation)
    .fetch_optional(&app.pool)
    .await
    .map_err(store::db)?;
    let Some((status, Some(value), true)) = previous else {
        return Ok(None);
    };
    if status != "completed" {
        return Ok(None);
    }
    let Ok(plan) = serde_json::from_value::<Plan>(value) else {
        return Ok(None);
    };
    if plan.validate().is_err() {
        return Ok(None);
    }
    Ok(reusable_search(&plan).and_then(|args| merge(args.clone(), delta)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mazimi_core::agent::REGION_CODES;

    fn scholarship() -> SearchArgs {
        SearchArgs {
            fields: vec!["education".into()],
            program_types: vec!["scholarship".into()],
            ..SearchArgs::default()
        }
    }

    #[test]
    fn only_checks_on_the_search_results_preserve_a_read_context() {
        use mazimi_core::agent::ProgramArgs;
        let search = ToolCall::SearchBenefits(scholarship());
        for program in [
            ProgramRef::Found,
            ProgramRef::Context,
            ProgramRef::Selected,
            ProgramRef::Saved,
        ] {
            for (next, ok) in [
                (
                    ToolCall::CheckEligibility(ProgramArgs { program }),
                    program == ProgramRef::Found,
                ),
                (ToolCall::GetPreparation(ProgramArgs { program }), false),
                (ToolCall::OpenFormFill(ProgramArgs { program }), false),
                (search.clone(), false),
            ] {
                let plan = Plan::new(vec![search.clone(), next]);
                assert_eq!(reusable_search(&plan).is_some(), ok);
            }
        }
    }

    #[test]
    fn residence_and_study_slots_commute_across_regions() {
        use StudyLevel::*;
        for &region in REGION_CODES {
            let place = format!("{}에 거주 중이에요", mazimi_core::region_label(region));
            for (degree, expected) in [
                ("고등학생", Secondary),
                ("학부생", Undergraduate),
                ("대학원생", Graduate),
                ("석사 과정", Masters),
                ("박사 과정", Doctoral),
                ("석·박사 통합과정", Integrated),
            ] {
                let school = format!("현재 {degree} 재학 중입니다");
                let mut plans = Vec::new();
                for turns in [
                    vec![place.clone(), school.clone()],
                    vec![school.clone(), place.clone()],
                    vec![format!("{place} {school}")],
                ] {
                    let mut args = scholarship();
                    for turn in turns {
                        let delta = change(&turn).unwrap_or_else(|| panic!("{turn}"));
                        args = merge(args, delta).unwrap();
                    }
                    assert_eq!(args.region.as_deref(), Some(region));
                    assert_eq!(args.enrollment_status.as_deref(), Some("enrolled"));
                    assert_eq!(args.audience.unwrap().level, Some(expected));
                    assert!(args.audience.unwrap().awards_only);
                    plans.push(args);
                }
                assert!(plans.windows(2).all(|w| w[0] == w[1]));
            }
        }
    }

    #[test]
    fn a_polite_ending_on_a_fact_does_not_change_the_requested_filters() {
        for &region in REGION_CODES {
            let place = mazimi_core::region_label(region);
            for wording in ["거주해", "살아", "살고 있어", "거주하는데", "거주하고 있어"]
            {
                let read = |ending: &str| {
                    let request = format!("저는 {place}에 {wording}{ending}");
                    let delta = change(&request).unwrap_or_else(|| panic!("{request}"));
                    merge(scholarship(), delta).unwrap()
                };
                let casual = read("");
                assert_eq!(casual.region.as_deref(), Some(region));
                assert_eq!(casual, read("요"));
            }
        }
    }

    #[test]
    fn a_new_topic_action_or_ambiguous_location_does_not_resume_a_read() {
        for text in [
            "전화번호 알려줘",
            "비밀번호 없이 진행해",
            "장학금 신청해 줘",
            "부모님 동의 대신 해 줘",
            "부산대에 재학 중",
            "서울 경기 둘 다",
            "광주시",
            "대전이랑 광주",
            "교통비 지원",
            "비밀번호는 1234",
            "대학원생은 아니야",
            "내가 직접 제출해",
            "그대로 승인",
            "장학금 인턴 공고",
            "프로필에 저장해",
        ] {
            assert!(change(text).is_none(), "{text}");
        }
        for text in [
            "학부모 돌봄 혜택",
            "원격대학 할인",
            "이번 학기 생활비",
            "박사후 연구원",
        ] {
            assert!(audience(text).and_then(|a| a.level).is_none(), "{text}");
        }
    }

    #[test]
    fn personal_intake_is_a_constraint_only_in_a_search() {
        for subject in ["개인이", "직접", "바로"] {
            for suffix in [
                "신청하는 것만 보고 싶어",
                "신청할 수 있는 것만",
                "접수 가능한 것만",
            ] {
                let text = format!("{subject} {suffix}");
                let query = change(&text).unwrap_or_else(|| panic!("{text}"));
                assert!(query.school.unwrap().direct_only);
            }
            for verb in ["신청해", "신청해요", "신청해줘", "접수해 주세요", "지원해"]
            {
                assert!(change(&format!("{subject} {verb}")).is_none());
            }
        }
        assert_eq!(
            audience("지금 신청 가능한 석사과정 장학금").unwrap().intake,
            None
        );
        assert_eq!(
            audience("석사과정 장학금 지금 신청할 수 있나")
                .unwrap()
                .intake,
            None
        );
        assert_eq!(
            audience("현재 박사과정에 재학 중").unwrap().intake,
            Some(IntakeStage::Continuing)
        );
        assert!(change("휴학 중이고 재학 중").is_none());
    }

    #[test]
    fn replacement_is_tied_to_a_direction_and_never_to_a_profile_field() {
        let initial = merge(scholarship(), change("세종에 살고 있어요").unwrap()).unwrap();
        for &code in REGION_CODES {
            let name = mazimi_core::region_label(code);
            for predicate in ["변경해 줘", "바꿔줘", "수정해 주세요"] {
                let final_consonant = (name.chars().last().unwrap() as u32 - 0xAC00) % 28;
                let suffix = if matches!(final_consonant, 0 | 8) {
                    "로"
                } else {
                    "으로"
                };
                let text = format!("{name}{suffix} {predicate}");
                let edited = merge(
                    initial.clone(),
                    change(&text).unwrap_or_else(|| panic!("{text}")),
                )
                .unwrap();
                assert_eq!(edited.region.as_deref(), Some(code));
            }
        }
        for &from in REGION_CODES {
            for &to in REGION_CODES {
                if from == to {
                    continue;
                }
                let shift = || Change {
                    from_region: Some(from),
                    region: Some(to),
                    ..Default::default()
                };
                let q = merge(scholarship(), shift()).unwrap();
                assert_eq!(q.region.as_deref(), Some(to));
                let explicit = merge(initial.clone(), shift());
                assert_eq!(explicit.is_some(), initial.region.as_deref() == Some(from));
                if let Some(result) = explicit {
                    assert_eq!(result.region.as_deref(), Some(to));
                }
            }
        }
        let shift = change("세종에서 제주로 바꿔 줘").unwrap();
        assert_eq!(shift.from_region, Some("sejong"));
        assert_eq!(shift.region, Some("jeju"));
        for command in [
            "주소를 강원으로 바꿔줘",
            "내 프로필 거주지 변경해줘",
            "제주로 변경해주고 전부 신청해",
            "서울 부산으로 바꿔 줘",
        ] {
            assert!(change(command).is_none(), "{command}");
        }
    }

    #[test]
    fn a_waived_nomination_is_a_search_restriction() {
        for who in ["기관", "학교", "대학", "교수"] {
            for requirement in ["추천", "추천서"] {
                for relative in ["신청할 수 있는 것만", "접수 가능한 것만"] {
                    let text = format!("{who} {requirement} 없이 {relative}");
                    let delta = change(&text).unwrap_or_else(|| panic!("{text}"));
                    let filtered = merge(scholarship(), delta).unwrap();
                    assert!(filtered.audience.unwrap().direct_only, "{text}");
                }
            }
        }
        for request in [
            "준비 서류 없이 장학금",
            "조회 기록 없이",
            "부모님 확인 없이",
            "개인정보 없이 검색",
        ] {
            assert!(!without_nomination(request));
        }
    }

    #[test]
    fn admissions_bind_to_the_course_and_do_not_transfer_between_degrees() {
        let initial = merge(scholarship(), change("대학원생").unwrap()).unwrap();
        let entering = merge(initial, change("입학 예정이에요").unwrap()).unwrap();
        let specific = merge(entering, change("석사과정").unwrap()).unwrap();
        assert_eq!(
            specific.audience.unwrap().intake,
            Some(IntakeStage::Entering)
        );
        let corrected = merge(specific, change("박사과정").unwrap()).unwrap();
        assert_eq!(corrected.audience.unwrap().intake, None);
        assert_eq!(
            corrected.audience.unwrap().level,
            Some(StudyLevel::Doctoral)
        );
    }

    #[test]
    fn preserve_filters_but_replace_explicitly_corrected_axes() {
        let mut prior = scholarship();
        prior.region = Some("incheon".into());
        prior.deadline_within_days = Some(10);
        prior.amount_min = Some(100000);
        prior.excluded_regions = vec!["jeju".into(), "gangwon".into()];
        prior.audience = Some(SearchAudience {
            level: Some(StudyLevel::Doctoral),
            intake: Some(IntakeStage::Entering),
            semester: Some(1),
            awards_only: true,
            direct_only: true,
        });
        let args = merge(prior, change("강원으로 학부 재학생").unwrap()).unwrap();
        assert_eq!(args.region.as_deref(), Some("gangwon"));
        assert_eq!(args.excluded_regions, ["jeju"]);
        let scope = args.audience.unwrap();
        assert_eq!(scope.level, Some(StudyLevel::Undergraduate));
        assert_eq!(scope.intake, Some(IntakeStage::Continuing));
        assert_eq!(scope.semester, None);
        assert!(scope.direct_only && scope.awards_only);
        assert_eq!(args.deadline_within_days, Some(10));
        assert_eq!(args.amount_min, Some(100000));
    }

    #[test]
    fn a_degree_is_never_an_implicit_write_or_a_plan_supplied_by_the_model() {
        let mut args = scholarship();
        args.audience = Some(SearchAudience {
            level: Some(StudyLevel::Masters),
            direct_only: true,
            ..Default::default()
        });
        let mut plan = Plan::new(vec![ToolCall::SearchBenefits(args)]);
        bind("장학금 추천해줘", &mut plan);
        let [ToolCall::SearchBenefits(s)] = plan.steps.as_slice() else {
            panic!()
        };
        assert!(s.audience.is_none());
    }
}
