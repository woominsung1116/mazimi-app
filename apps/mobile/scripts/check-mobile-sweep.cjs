// Findings of the mobile audit of 2026-12-24. Loads the shipped modules or reads the screens; no network.
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const ts = require("typescript");

const read = file => fs.readFileSync(path.resolve(__dirname, "..", file), "utf8");
/** A module without runtime imports, or with `mocks` for them. */
function load(file, mocks = {}) {
  const module = { exports: {} };
  const source = ts.transpileModule(read(file), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, esModuleInterop: true } }).outputText;
  new Function("require", "module", "exports", source)(name => { if (name in mocks) return mocks[name]; throw new Error(`Unmocked dependency ${name}`); }, module, module.exports);
  return module.exports;
}

test("a double tap on 다음 moves one step (M4)", () => {
  const { createStepLock } = load("lib/stepLock.ts");
  // The first screen: the second tap still lands on it, before the next one is mounted.
  const first = createStepLock();
  first.arrive(0);
  assert.equal(first.tap(5000), true);
  assert.equal(first.tap(5150), false, "the same screen does not push twice");
  // The next screen, shown by the first tap: its button is under the finger.
  const second = createStepLock();
  second.arrive(5100);
  assert.equal(second.tap(5250), false, "a tap meant for the screen before");
  assert.equal(second.tap(5700), true, "a tap once the screen has come in");
  // The same screen shown again: the stack kept it, so it was mounted long ago.
  second.arrive(65000);
  assert.equal(second.tap(65350), false, "a kept screen has just come in too");
  assert.equal(second.tap(65600), true);
  // Coming back, or a save that failed: the button works again.
  assert.equal(first.tap(8000), true);
  const frame = read("components/OnboardingFrame.tsx");
  assert.match(frame, /useFocusEffect\(useCallback\(\(\) => lock\.arrive\(performance\.now\(\)\), \[lock\]\)\)/);
  assert.match(frame, /onPress=\{disabled \? onBlocked : \(\) => step\(next\)\}/);
  assert.match(frame, /onPress=\{\(\) => step\(onSkip\)\}/);
});

test("no sheet is wrapped in its own pressable backdrop (M5)", () => {
  // A Pressable is one accessibility element: what it wraps cannot be reached with VoiceOver.
  const files = ["app", "components"].flatMap(dir => fs.readdirSync(path.resolve(__dirname, "..", dir), { recursive: true }).filter(f => f.endsWith(".tsx")).map(f => `${dir}/${f}`));
  assert.ok(files.length > 60);
  for (const file of files) {
    const source = ts.createSourceFile(file, read(file), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    const visit = node => {
      if (ts.isJsxElement(node) && /^(Pressable|Tappable|TouchableOpacity)$/.test(node.openingElement.tagName.getText()) && !/accessible=\{false\}/.test(node.openingElement.getText()))
        assert.doesNotMatch(node.getText(), /<(TextInput|DateSelect|ScrollView)\b/, `${file}: ${node.openingElement.getText().slice(0, 80)}`);
      ts.forEachChild(node, visit);
    };
    visit(source);
  }
});

test("a failed profile or settings read is never shown as an answer (M7)", () => {
  const profile = read("app/(tabs)/profile.tsx");
  assert.match(profile, /profileState === "error" \? <Pressable [^\n]*profile\.refetch\(\)[^\n]*\{PROFILE_LOAD_ERROR\}/);
  assert.ok(profile.indexOf('profileState === "error"') < profile.indexOf("추천에 필요한 정보를 더 입력해 주세요"));
  assert.match(profile, /profileState === "none" \? "\/onboarding\?mode=edit" : "\/profile-edit"/, "only a member without conditions enters them from the start");
  assert.match(profile, /query\.isError && !query\.data \? <Pressable [\s\S]{0,260}다시 시도<\/Text><\/Pressable> : toggle/);
  assert.equal((profile.match(/<FigmaToggle /g) ?? []).length, (profile.match(/setting\((item\.label|AI_TRAINING_SETTING), \w+, <FigmaToggle /g) ?? []).length, "every switch goes through it");
  assert.match(read("components/RecommendationList.tsx"), /user && !profile \? <ConditionsState /);
  const state = read("components/ConditionsState.tsx");
  assert.ok(state.indexOf('state === "error"') < state.indexOf("맞춤 혜택을 찾아볼까요?"));
});

test("home invites a member without conditions to enter them, and never blames conditions nobody gave (M8)", () => {
  const home = read("app/(tabs)/index.tsx");
  const invite = home.indexOf("!!user && !profile && activeCategory !== CAMPUS_TAB ? <ConditionsState "), empty = home.indexOf("이 조건에 맞는 혜택이 아직 없어요");
  assert.ok(invite > 0 && invite < empty, "decided before the empty list");
});

test("the count of other conditions is never shown as the count of these (M9)", async () => {
  const items = new Map();
  const { countFor, readCandidateCount, saveCandidateCount } = load("lib/candidateCount.ts", { "@react-native-async-storage/async-storage": { __esModule: true, default: { getItem: async k => items.get(k) ?? null, setItem: async (k, v) => { items.set(k, v); } } } });
  await saveCandidateCount("u", 475, 12);
  const stored = await readCandidateCount("u");
  assert.equal(countFor(stored, null), 475, "a start: the last count until the profile is read");
  assert.equal(countFor(stored, 12), 475, "the same saved conditions");
  assert.equal(countFor(stored, 13), null, "changed conditions: 찾는 중이에요");
  items.set([...items.keys()][0], "475");
  const old = await readCandidateCount("u");
  assert.equal(countFor(old, null), 475);
  assert.equal(countFor(old, 13), null, "a count from an older build is not known to fit");
});

test("a save returns when the server has saved, not when the recommendations are ready (M9)", () => {
  assert.doesNotMatch(read("lib/conditions.ts"), /await invalidateAfterWrite/);
});

test("a failed save gives the server's reason above the button (M11)", () => {
  for (const file of ["app/profile-edit.tsx", "app/onboarding/step3.tsx"]) {
    const source = read(file);
    assert.match(source, /catch \(e\) \{ setError\(`정보를 저장하지 못했어요\. \$\{apiErrorText\(e\)\}`\)/, file);
    assert.doesNotMatch(source, /연결을 확인하고 다시 시도해 주세요/, `${file}: the connection is only blamed when it failed`);
  }
  const edit = read("app/profile-edit.tsx");
  assert.ok(edit.indexOf("<SaveError ") > edit.indexOf("</ScrollView>"), "in the footer");
  const frame = read("components/OnboardingFrame.tsx");
  assert.ok(frame.indexOf("<SaveError ") > frame.indexOf("</ScrollView>"));
  const { apiErrorText } = load("lib/errorCopy.ts");
  assert.equal(apiErrorText({ status: 429, message: "요청이 너무 많아요. 1분 뒤 다시 시도해 주세요." }), "요청이 너무 많아요. 1분 뒤 다시 시도해 주세요.");
  assert.equal(apiErrorText({ status: 0, message: "Network request failed" }), "연결을 확인한 뒤 다시 시도해 주세요.");
});

test("a failed list names the real reason, offers a retry and counts nothing (LOW 1, 4, 5)", () => {
  assert.match(read("app/notifications.tsx"), /query\.isError \? "다시 시도" : "관심 혜택 보기"/);
  for (const file of ["app/(tabs)/explore.tsx", "app/(tabs)/index.tsx", "app/notifications.tsx"]) {
    assert.match(read(file), /\? errorCopy\((programs|cardsQuery|query)\.error\)/, file);
    assert.doesNotMatch(read(file), /연결을 확인한 뒤 다시 시도해 주세요/, file);
  }
  assert.match(read("app/(tabs)/manage.tsx"), /saved\.data \? items\.length : "—"/);
  assert.equal((read("app/applications.tsx").match(/!query\.data \? label :/g) ?? []).length, 2);
});

test("도움말 names the buttons as the app does (LOW 9)", () => {
  const { OFFICIAL_LINK_LABEL } = { OFFICIAL_LINK_LABEL: /OFFICIAL_LINK_LABEL = "([^"]+)"/.exec(read("lib/displayCopy.ts"))[1] };
  const help = read("app/help.tsx");
  assert.ok(help.includes(`‘${OFFICIAL_LINK_LABEL}’`));
  assert.ok(help.includes("마이페이지에서 계정 관리"));
});

test("no text or input grows past what its layout holds (M6)", () => {
  const text = read("components/Text.tsx");
  assert.match(text, /<NativeText maxFontSizeMultiplier=\{scale\} /);
  assert.match(text, /createContext\(LAYOUT_TEXT_SCALE\)/);
  assert.match(read("components/AgentCards.tsx"), /<ReadingText>\s*\{message\?\.answer [\s\S]*?warnings[^\n]*\n\s*<\/ReadingText>/, "the assistant's answer is running text");
  assert.match(read("components/TextInput.tsx"), /<NativeTextInput maxFontSizeMultiplier=\{LAYOUT_TEXT_SCALE\} /);
  const files = ["app", "components"].flatMap(dir => fs.readdirSync(path.resolve(__dirname, "..", dir), { recursive: true }).filter(f => f.endsWith(".tsx")).map(f => `${dir}/${f}`));
  for (const file of files) {
    if (["components/Text.tsx", "components/TextInput.tsx"].includes(file)) continue;
    for (const [, names] of read(file).matchAll(/import \{([^}]*)\} from ["']react-native["']/g))
      assert.doesNotMatch(names, /(^|[\s,])(Text|TextInput)\s*(,|$)/, `${file}: the app's own Text and TextInput carry the limit`);
  }
});

test("해당 없음 takes the school away and shows no school field (M3)", () => {
  const { hasSchool } = load("lib/profileCodes.ts");
  assert.deepEqual(["enrolled", "on_leave", "graduated", "research_student", "not_student", "", null].map(hasSchool), [true, true, true, true, false, false, false]);
  assert.match(read("app/onboarding/school.tsx"), /\{hasSchool\(enrollmentStatus\) && <View/);
  assert.match(read("app/profile-edit.tsx"), /\{hasSchool\(draft\.enrollmentStatus\) && <View/);
  const { useOnboardingStore } = load("store/onboarding.ts", { zustand: require("zustand"), "@/constants/regions": { findRegion: () => undefined }, "@/lib/optionalAnswers": { EMPTY_OPTIONAL_ANSWERS: {} }, "@/lib/profileCodes": load("lib/profileCodes.ts") });
  useOnboardingStore.setState({ enrollmentStatus: "enrolled", schoolName: "부산대학교", schoolType: "university" });
  useOnboardingStore.getState().chooseEnrollment("not_student", "");
  const { enrollmentStatus, schoolName, schoolType } = useOnboardingStore.getState();
  assert.deepEqual([enrollmentStatus, schoolName, schoolType], ["not_student", "", ""]);
});

test("신청 이력 names the opening date of a benefit that is not open yet (M2)", () => {
  const { deadlineLabel } = load("lib/deadline.ts");
  const source = read("app/applications.tsx");
  const shown = source.match(/deadlineLabel\((\{ effective_deadline: item\.deadline[^}]*\})\)/);
  const label = (item, now) => deadlineLabel(new Function("item", `return ${shown[1]}`)(item), now);
  const now = Date.parse("2026-12-24T03:00:00Z");
  assert.equal(label({ deadline: "2027-01-31", application_start_at: "2026-12-31T15:00:00Z", program_status: "open" }, now), "2027.01.01 모집 예정");
  assert.equal(label({ deadline: "2026-12-31", application_start_at: "2026-12-01T00:00:00Z", program_status: "open" }, now), "D-7");
  assert.equal(label({ deadline: "2026-12-31" }, now), "D-7", "a server that does not send the start date");
});

const jsx = (type, props) => ({ type, props: props ?? {} });
const runtime = { jsx, jsxs: jsx, Fragment: "Fragment" };
/** Like load, for a component file. */
function loadScreen(file, mocks) {
  const module = { exports: {} };
  const source = ts.transpileModule(read(file), { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022, jsx: ts.JsxEmit.ReactJSX, esModuleInterop: true } }).outputText;
  new Function("require", "module", "exports", source)(name => { if (name === "react/jsx-runtime") return runtime; if (name in mocks) return mocks[name]; throw new Error(`Unmocked dependency ${name}`); }, module, module.exports);
  return module.exports;
}

test("a long provider name never cuts the date of a benefit (M2)", () => {
  const MetaLine = loadScreen("components/MetaLine.tsx", { react: {}, "react-native": { View: "View" }, "./Text": { __esModule: true, default: "Text" } }).default;
  const style = node => Object.assign({}, ...[node.props.style].flat(Infinity).filter(Boolean));
  const row = MetaLine({ provider: "부산광역시 청년산학국 청년정책과", date: "2027.03.01 모집 예정", separator: "・", style: { fontSize: 12 } });
  const texts = [row.props.children].flat(Infinity).flatMap(c => c?.type === "Fragment" ? c.props.children : [c]).filter(c => c?.type === "Text");
  const provider = texts.find(t => t.props.children === "부산광역시 청년산학국 청년정책과"), date = texts.find(t => t.props.children === "2027.03.01 모집 예정");
  assert.equal(style(row).flexDirection, "row");
  assert.deepEqual([style(provider).flexShrink, provider.props.numberOfLines], [1, 1], "the name gives way");
  assert.equal(style(date).flexShrink, 0, "the date stays whole");
  // Every one-line place that joins a name and a date uses it.
  for (const file of ["components/FigmaUI.tsx", "components/Discovery.tsx", "app/applications.tsx"]) {
    assert.match(read(file), /<MetaLine /, file);
    assert.doesNotMatch(read(file), /numberOfLines=\{1\}>[^\n]*deadlineLabel\(/, file);
  }
});

test("preparation and assistant of a closed benefit say so and offer no retry (M2)", () => {
  const show = (query) => {
    const { notOpenYet, deadlineLabel, deadlineTone } = load("lib/deadline.ts");
    const ApiRequestError = class extends Error { constructor(status) { super(); this.status = status; } };
    const screen = loadScreen("components/UnavailableProgram.tsx", {
      react: {}, "expo-router": { useRouter: () => ({}) }, "@tanstack/react-query": { useQuery: () => query(ApiRequestError) },
      "@/components/FigmaUI": { EmptyState: "EmptyState" }, "@/lib/api": { api: {}, ApiRequestError, displayTitle: p => p.title },
      "@/lib/deadline": { notOpenYet, deadlineLabel, deadlineTone }, "@/lib/errorCopy": { NOT_FOUND_PROGRAM: "없어요" },
    }).default({ programId: "p", children: "retry" });
    return screen.type === "EmptyState" ? [screen.props.title, screen.props.action] : screen.props.children;
  };
  const detail = data => show(() => ({ data: { title: "혜택", ...data } }));
  assert.deepEqual(detail({ program_status: "closed", application_end_at: "2099-01-01T00:00:00Z" }), ["마감", "혜택 상세 보기"]);
  assert.deepEqual(detail({ program_status: "active", application_end_at: "2020-01-01T00:00:00Z" }), ["마감", "혜택 상세 보기"]);
  assert.deepEqual(detail({ program_status: "upcoming" }), ["모집 예정", "혜택 상세 보기"]);
  assert.deepEqual(show(E => ({ error: new E(404) })), ["없어요", "다른 혜택 보기"]);
  assert.equal(detail({ program_status: "active" }), "retry", "open: the failed request may be tried again");
  assert.equal(show(E => ({ error: new E(503) })), "retry");
});

test("the refresh spinner turns only for the user's own pull", async () => {
  const states = [];
  const { usePullToRefresh } = load("lib/usePullToRefresh.ts", { react: { useState: v => [v, next => states.push(next)] } });
  let finish;
  const pull = usePullToRefresh(() => new Promise(resolve => { finish = resolve; }));
  assert.equal(pull.refreshing, false);
  pull.onRefresh();
  assert.deepEqual(states, [true]);
  finish(); await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(states, [true, false]);
  const failing = usePullToRefresh(() => Promise.reject(new Error("offline")));
  failing.onRefresh(); await new Promise(resolve => setImmediate(resolve));
  assert.equal(states.at(-1), false, "a failed refresh ends it too");
  const files = ["app", "components"].flatMap(dir => fs.readdirSync(path.resolve(__dirname, "..", dir), { recursive: true }).filter(f => f.endsWith(".tsx")).map(f => `${dir}/${f}`));
  assert.deepEqual(files.filter(f => /refreshing=\{[^}]*isRefetching/.test(read(f))), [], "a refetch behind the user's back turns no spinner");
});

test("a screen is reused only while it is on top, never moved up from below", () => {
  const { sameOnTop } = load("lib/sameOnTop.ts");
  const stack = (...routes) => ({ index: 0, routes: [{ name: "__root", state: { index: routes.length - 1, routes } }] });
  const detail = id => ({ name: "programs/[id]", params: { id } }), help = { name: "similar-benefits" };
  const reused = (state, name, params) => {
    const id = sameOnTop(state, name, params);
    return id !== undefined && state.routes[0].state.routes.some(r => r.name === name && id === sameOnTop(state, r.name, r.params));
  };
  assert.equal(reused(stack(detail("a")), "programs/[id]", { id: "a" }), true, "a second quick tap opens nothing new");
  assert.equal(reused(stack(detail("a"), help), "programs/[id]", { id: "a" }), false, "below another screen it stays where it is");
  assert.equal(reused(stack(detail("a"), help, detail("b")), "programs/[id]", { id: "a" }), false, "another programme is another screen");
  assert.equal(reused(stack({ name: "login", params: { return: "1" } }), "login", {}), true, "a query is no other screen");
  assert.equal(sameOnTop(undefined, "login", {}), undefined, "before the navigator is ready");
  const layout = read("app/_layout.tsx");
  assert.ok((layout.match(/dangerouslySingular=\{onTop\}/g) ?? []).length > 10);
  assert.doesNotMatch(layout, /dangerouslySingular(?!=\{onTop\})/);
});

test("the end of onboarding closes the steps that are open, however many", () => {
  const { openSteps } = load("lib/openSteps.ts");
  const at = (...names) => openSteps(names.map(name => ({ name })));
  const steps = ["onboarding/index", "onboarding/step1", "onboarding/step2", "onboarding/school", "onboarding/step3"];
  assert.equal(at("(tabs)", "programs/[id]", ...steps), 5);
  assert.equal(at("(tabs)", ...steps.slice(0, 4), ...steps.slice(1)), 8, "sent back to 지역 after a refused save");
  assert.equal(at("(tabs)", ...steps, "programs/[id]", ...steps), 5, "only those on top");
  assert.equal(at(...steps), 0, "nothing below to return to");
  assert.match(read("app/onboarding/step3.tsx"), /const steps = openSteps\(navigation\.getState\(\)\?\.routes\);\s*if \(mode === "edit" && steps\) \{ router\.dismiss\(steps\); return; \}/);
});
