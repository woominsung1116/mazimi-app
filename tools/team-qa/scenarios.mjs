export function requireThat(ok, reason) {
  if (!ok) throw new CheckError(reason);
}
export class CheckError extends Error {}

// App hydration can replace a visible node while Playwright waits for it to stop moving.
// Re-resolve just the locator once. A tap, input, or submission must never be repeated.
export async function show(el, hint) {
  for (let attempt = 0; attempt < 2; attempt++) {
    try {
      await el.waitFor({ state: "visible" });
      await el.scrollIntoViewIfNeeded();
      return;
    } catch (error) {
      if (!error.message?.includes("Element is not attached to the DOM")) break;
    }
  }
  throw new CheckError(`‘${hint}’ 항목을 찾지 못했어요.`);
}

// Only reviewed actions run. The chat never enters a field, URL or selector.
export async function exercise({ key, page, base, state, check }) {
  const { items } = state;
  const text = (label) => page.getByText(label, { exact: true }).filter({ visible: true }).last();
  const named = (label) => page.getByLabel(label, { exact: true }).filter({ visible: true }).last();
  const see = (label) => show(text(label), label);
  const go = async (route) => {
    await page.goto(base + route, { waitUntil: "domcontentloaded" });
    await page.evaluate(() => document.fonts.ready);
  };
  const click = async (label, byName = false) => {
    const target = byName ? named(label) : text(label);
    await show(target, label);
    await target.click();
  };
  const explore = async () => {
    await go("/explore");
    await show(named("혜택 검색 열기"), "검색 버튼");
  };
  const openSearch = async () => {
    await click("혜택 검색 열기", true);
    await show(named("혜택 검색"), "검색창");
  };
  const query = async (value) => {
    const input = named("혜택 검색");
    await input.fill(value);
    await input.press("Enter");
  };
  const filters = ["대상 필터", "카테고리 필터", "모집 상태 필터", "소득 구간 필터", "정렬"];
  const hidden = async () => {
    for (const f of filters) requireThat(!(await named(f).isVisible()), `검색 중에 ${f}가 보여요.`);
  };
  const banner = named("빠른 설문, " + state.survey.title);
  const openSurvey = async () => {
    await go("/");
    await show(banner, "설문 배너");
    await page.waitForTimeout(260);
  };
  const input = page.getByLabel("비서에게 맡길 일", { exact: true }).first();
  switch (key) {
    case "start":
      await go("/");
      await check("launchApp", async () => {
        await see("마감 임박 혜택");
      });
      await check("inspect", async () => {
        await see("탐색");
        await see("홈");
      });
      break;
    case "search":
      await explore();
      await check("inspect", async () => {
        for (const f of filters) await show(named(f), f);
        await see(items[0].title);
      });
      await check(
        "tapOn",
        async () => {
          await openSearch();
          await hidden();
        },
        "혜택 검색 열기",
      );
      await check("inputText", async () => {
        await named("혜택 검색").fill("토익");
        await see("추천 검색어");
        await see(items[2].title);
        await hidden();
      });
      await check(
        "tapOn",
        async () => {
          await click(items[2].title);
          await see("1건");
          await see(items[2].title);
          await hidden();
        },
        items[2].title,
      );
      await check(
        "tapOn",
        async () => {
          await click("검색 닫기", true);
          for (const f of filters) await show(named(f), f);
          await see(items[0].title);
        },
        "검색 닫기",
      );
      break;
    case "local":
      await explore();
      await check("inspect", async () => {
        await see(items[10].title);
        await see(items[12].title);
        requireThat(
          state.seen.some((r) => r.region === "busan" && r.district === "26410"),
          "지역 요청에 금정구가 빠졌어요.",
        );
      });
      await check("inspect", async () => {
        requireThat(!(await text(items[11].title).isVisible()), "해운대구 전용 혜택이 섞였어요.");
      });
      await check("inputText", async () => {
        await openSearch();
        await query("도서비");
        await see(items[10].title);
        await see(items[12].title);
        await hidden();
        const scoped = state.seen.filter((r) => r.q === "도서비");
        requireThat(
          scoped.length && scoped.every((r) => r.region === "busan" && r.district === "26410"),
          "검색 중 지역이 바뀌었어요.",
        );
        requireThat(!(await text(items[11].title).isVisible()), "다른 구의 혜택이 끼어들었어요.");
      });
      break;
    case "related":
      await explore();
      await check("inputText", async () => {
        await openSearch();
        await query("토익 응시료 지원");
        await see(items[2].title);
      });
      await check("inspect", async () => {
        await see("이런 혜택도 찾아보세요");
        await see(items[4].title);
        requireThat(
          (await page.getByText(items[2].title, { exact: true }).count()) === 1,
          "같은 혜택이 두 번 나왔어요.",
        );
      });
      await check("inputText", async () => {
        await query("토익 플래너");
        await see("검색 결과가 없어요");
        await see("다른 검색어로 찾아보세요");
        await hidden();
      });
      break;
    case "detail":
      await go("/programs/" + items[2].id);
      await check("inspect", async () => {
        await see(items[2].title);
      });
      await check(
        "tapOn",
        async () => {
          await page.getByRole("tab", { name: "자격 조건" }).click();
          await see("맞지 않음 1개");
          await see("확인 필요 1개");
          await see("비슷한 혜택 찾기");
        },
        "자격 조건",
      );
      await check(
        "tapOn",
        async () => {
          await click("비슷한 혜택 찾기");
          await see(items[4].title);
          requireThat(!(await text(items[2].title).isVisible()), "맞지 않는 원래 혜택이 대안에 있어요.");
        },
        "비슷한 혜택 찾기",
      );
      await check("back", async () => {
        await click("기존 혜택으로 돌아가기");
        await see("비슷한 혜택 찾기");
      });
      break;
    case "brand":
    case "guest":
      await go("/programs/" + items[3].id);
      await check("inspect", async () => {
        await see(items[3].title);
        await see("브랜드 즐겨찾기");
        if (key === "brand") await see("하루영어의 다른 혜택");
      });
      if (key === "guest") {
        await check(
          "tapOn",
          async () => {
            await click("브랜드 즐겨찾기");
            await see("가입·로그인하고 계속하기");
          },
          "브랜드 즐겨찾기",
        );
        await check("inspect", async () => {
          requireThat(
            !state.favorite() && !state.writes.some(({ p }) => p.endsWith("/favorite")),
            "비회원 상태에서 즐겨찾기가 변경됐어요.",
          );
        });
        break;
      }
      await check(
        "tapOn",
        async () => {
          await click("브랜드 즐겨찾기");
          await see("즐겨찾기 해제");
          requireThat(state.favorite(), "즐겨찾기에 저장되지 않았어요.");
        },
        "브랜드 즐겨찾기",
      );
      await check(
        "tapOn",
        async () => {
          await click("하루영어의 다른 혜택 보기", true);
          await see("공개 혜택 2건");
          await see(items[6].title);
          requireThat(!(await text(items[0].title).isVisible()), "관련 없는 혜택이 섞였어요.");
        },
        "다른 혜택 보기",
      );
      await check(
        "tapOn",
        async () => {
          await click("즐겨찾기 해제");
          await page.waitForTimeout(250);
          requireThat(
            !state.favorite() && !(await text("즐겨찾기 해제").isVisible()),
            "해제 상태가 반영되지 않았어요.",
          );
          requireThat(
            !state.writes.some(({ p }) => p.includes("notification")),
            "알림 설정이 함께 바뀌었어요.",
          );
        },
        "즐겨찾기 해제",
      );
      break;
    case "survey":
      await check("scroll", async () => {
        await openSurvey();
        const bg = (el) => el.evaluate((e) => getComputedStyle(e).backgroundColor);
        const color = await bg(banner);
        requireThat(
          !color.endsWith(", 0)") && color === (await bg(named("마지미 비서"))),
          "홈 배너 배경색이 서로 달라요.",
        );
      });
      await check(
        "tapOn",
        async () => {
          await banner.click();
          await see("답변 보내기");
          requireThat(
            await page.getByRole("button", { name: "답변 보내기" }).isDisabled(),
            "고르기 전에도 보낼 수 있어요.",
          );
        },
        "한 문항 설문",
      );
      await check(
        "tapOn",
        async () => {
          await click("어학");
          requireThat(!state.answers.length, "선택만 했는데 전송됐어요.");
        },
        "어학",
      );
      await check(
        "tapOn",
        async () => {
          await click("답변 보내기");
          await see("답변해 주셔서 고마워요");
          requireThat(JSON.stringify(state.answers) === "[[0]]", "선택한 답이 한 번만 기록되지 않았어요.");
        },
        "답변 보내기",
      );
      await check(
        "tapOn",
        async () => {
          await click("홈으로 돌아가기");
          await go("/");
          await see("마감 임박 혜택");
          await page.waitForTimeout(420);
          requireThat(!(await banner.isVisible()), "이미 응답한 설문이 다시 보였어요.");
        },
        "홈으로 돌아가기",
      );
      break;
    case "branch":
      await check(
        "tapOn",
        async () => {
          await openSurvey();
          await banner.click();
          await see("어학");
        },
        "빠른 설문",
      );
      await check(
        "tapOn",
        async () => {
          await click("어학");
          await click("다음");
          await see("어떤 어학 혜택이 필요한가요?");
        },
        "다음",
      );
      await check("back", async () => {
        await click("이전 질문", true);
        await page.getByRole("button", { name: "취업", exact: true }).last().click();
        await see("답변 보내기");
      });
      await check(
        "tapOn",
        async () => {
          await click("답변 보내기");
          await see("답변해 주셔서 고마워요");
          requireThat(JSON.stringify(state.answers) === "[[3]]", "앞서 취소한 답이 함께 전송됐어요.");
        },
        "답변 보내기",
      );
      break;
    case "popup":
      await explore();
      await check("inspect", async () => {
        await see("한 번만 골라 주세요");
      });
      await check(
        "tapOn",
        async () => {
          await click("자격증");
          await see("답변해 주셔서 고마워요");
          requireThat(
            JSON.stringify(state.answers) === "[[1]]",
            "한 번 누른 답변이 제대로 기록되지 않았어요.",
          );
        },
        "자격증",
      );
      await check(
        "tapOn",
        async () => {
          await click("탐색으로 돌아가기");
          await explore();
          await page.waitForTimeout(1250);
          requireThat(!(await text("한 번만 골라 주세요").isVisible()), "같은 설문이 다시 떴어요.");
        },
        "탐색으로 돌아가기",
      );
      break;
    case "assistant":
      await go("/agent");
      await check("inputText", async () => {
        await show(input, "비서 입력창");
        await input.fill("영어 공부 혜택 찾아줘");
      });
      await check(
        "tapOn",
        async () => {
          await click("보내기", true);
          await see("어떤 목적으로 영어를 공부하고 싶으세요?");
          await see("직접 입력");
          requireThat(!state.goals.length, "목적을 고르기 전에 요청이 전송됐어요.");
        },
        "보내기",
      );
      await check(
        "tapOn",
        async () => {
          await click("시험 준비");
          await see("어학시험 응시료를 지원하는 혜택을 찾았어요.");
        },
        "시험 준비",
      );
      await check("inspect", async () => {
        requireThat(
          state.goals.length === 1 && /토익/.test(state.goals[0]),
          "고른 목적이 정확히 한 번 전달되지 않았어요.",
        );
      });
      break;
    default:
      throw new CheckError("담당이 정해지지 않았어요.");
  }
}
