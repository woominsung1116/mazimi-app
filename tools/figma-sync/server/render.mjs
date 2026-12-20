// Only this section on the existing Admin page belongs to the live preview.
// Node IDs and work state are recorded outside the design file.
export const fileKey = "ZRSB1RNlOKD7arLZUOL9OU";
export const currentPageId = "1:6";
export const sectionId = "346:1420";
const placeholderId = "346:1424";

export function canvasCode(item, previous, inspect = false) {
  const { kind, state, surface, title, caption, questions, w, h, label, step } = item;
  const data = {
    page: currentPageId,
    section: sectionId,
    placeholder: placeholderId,
    inspect,
    previous: previous && { host: previous.host, content: previous.content },
    item: { kind, state, surface, title, caption, questions, w, h, label, step },
  };
  // No template expansion, commands, URL, account identifier or PNG from the
  // queue can be executed on the canvas. Only a quoted data value is inserted.
  return "return await (" + draw.toString() + ")(JSON.parse(" + JSON.stringify(JSON.stringify(data)) + "));";
}

// This function runs in the Figma Plugin API sandbox, without Node globals.
async function draw(data) {
  const { item, previous } = data;
  const page = await figma.getNodeByIdAsync(data.page);
  if (!page || page.type !== "PAGE") throw Error("Admin page missing");
  await figma.setCurrentPageAsync(page);
  const dock = await figma.getNodeByIdAsync(data.section);
  if (!dock || dock.type !== "SECTION" || dock.parent?.id !== page.id) throw Error("Preview section missing");
  const empty = dock.children.find((n) => n.id === data.placeholder && n.type === "TEXT");
  const prior = previous && dock.children.find((n) => n.id === previous.host && n.type === "FRAME");
  const old = prior && prior.children.find((n) => n.id === previous.content && n.type === "FRAME");
  const dedicated = old && prior.children.length === 1;
  const ids = [],
    removed = [],
    assets = [];
  if (data.inspect) {
    return {
      section: dock.id,
      host: prior?.id,
      content: old?.id,
      owned: !!dedicated,
      images: old
        ? old
            .findAllWithCriteria({ types: ["RECTANGLE"] })
            .filter((n) => n.fills?.some?.((f) => f.type === "IMAGE"))
            .map((n) => n.id)
        : [],
    };
  }
  const result = (host, content) => {
    const any = dock.children.some((n) => n.type === "FRAME" && n.visible);
    if (empty && empty.visible === any) {
      empty.visible = !any;
      ids.push(empty.id);
    }
    let w = 2856,
      h = 330;
    for (const n of dock.children)
      if (n.visible) {
        w = Math.max(w, n.x + n.width + 48);
        h = Math.max(h, n.y + n.height + 60);
      }
    dock.resizeWithoutConstraints(Math.ceil(w), Math.ceil(h));
    return {
      section: dock.id,
      host: host?.id,
      content: content?.id,
      ids: ids.concat(dock.id),
      removed,
      assets,
      box: host ? [host.x, host.y, host.width, host.height] : null,
    };
  };
  if (item.kind === "campaign" && (item.state === "discarded" || item.state === "ended")) {
    if (old) {
      removed.push(old.id);
      if (dedicated) {
        removed.push(prior.id);
        prior.remove();
      } else {
        ids.push(prior.id);
        old.remove();
      }
    }
    return result(null, null);
  }

  // The cloud canvas offers Noto Sans KR, with full Hangul coverage.
  const family = "Noto Sans KR";
  for (const style of ["Regular", "Medium", "Bold"]) await figma.loadFontAsync({ family, style });
  const ink = "15263D",
    muted = "56677E",
    line = "DCE5EB",
    green = "087756",
    white = "FFFFFF";
  function paint(hex) {
    if (!hex) return [];
    const v = parseInt(hex, 16);
    return [{ type: "SOLID", color: { r: (v >> 16) / 255, g: ((v >> 8) & 255) / 255, b: (v & 255) / 255 } }];
  }
  function add(parent, n, name) {
    parent.appendChild(n);
    n.name = name;
    ids.push(n.id);
    return n;
  }
  function group(
    parent,
    name,
    w,
    gap = 0,
    pad = 0,
    bg = null,
    radius = 0,
    horizontal = false,
    component = false,
  ) {
    const direction = horizontal ? "HORIZONTAL" : "VERTICAL";
    const n = add(
      parent,
      component ? figma.createComponent() : figma.createAutoLayout(direction, { name }),
      name,
    );
    n.layoutMode = direction;
    n.resize(w, 10);
    n.primaryAxisSizingMode = horizontal ? "FIXED" : "AUTO";
    n.counterAxisSizingMode = horizontal ? "AUTO" : "FIXED";
    n.paddingLeft = n.paddingRight = n.paddingTop = n.paddingBottom = pad;
    n.itemSpacing = gap;
    n.fills = paint(bg);
    n.cornerRadius = radius;
    n.clipsContent = false;
    return n;
  }
  function word(parent, name, s, w, size, color = ink, style = "Medium", align = "LEFT") {
    const t = add(parent, figma.createText(), name);
    t.fontName = { family, style };
    t.fontSize = size;
    t.characters = s;
    t.lineHeight = { unit: "PIXELS", value: Math.round(size * 1.5) };
    t.fills = paint(color);
    t.resize(w, 10);
    t.textAutoResize = "HEIGHT";
    t.textAlignHorizontal = align;
    return t;
  }
  function rect(p, name, w, h, fill, r = 0) {
    const n = add(p, figma.createRectangle(), name);
    n.resize(w, h);
    n.fills = paint(fill);
    n.cornerRadius = r;
    return n;
  }
  function border(n) {
    n.strokes = paint(line);
    n.strokeWeight = 1;
    n.strokeAlign = "INSIDE";
  }
  function image(p, name, w, h, r = 0) {
    const n = rect(p, name, w, h, "F3F5F7", r);
    assets.push(n.id);
    return n;
  }
  const popup = item.surface === "interest";
  const preview = item.kind === "preview";
  const heading = preview
    ? item.label + "  ·  " + item.step
    : (popup ? "퀵 팝업" : "홈 배너") + "  ·  " + (item.state === "draft" ? "초안" : "게시본");
  const options = {};
  function option(p, s, i, next, tile = false) {
    const route = next !== null;
    const type = (tile ? "카드 / " : "목록 / ") + (route ? "다음 질문" : "기본");
    if (!options[type]) {
      const row = group(
        p,
        ".선택지 / " + type,
        tile ? 150 : 310,
        tile ? 4 : 10,
        12,
        tile ? "F7F9FA" : white,
        12,
        !tile,
        true,
      );
      row.counterAxisAlignItems = "CENTER";
      border(row);
      if (tile) {
        row.minHeight = 88;
        row.paddingTop = 24;
        row.paddingBottom = 8;
        row.primaryAxisAlignItems = "CENTER";
        const radio = rect(row, "선택", 16, 16, white, 8);
        border(radio);
        radio.layoutPositioning = "ABSOLUTE";
        radio.x = 124;
        radio.y = 10;
        word(row, "내용", s, 126, 14, ink, "Bold", "CENTER");
        if (route) word(row, "다음 질문", "→ 질문 " + (next + 1), 126, 12, green, "Medium", "CENTER");
      } else {
        row.minHeight = 54;
        word(row, "내용", s, route ? 184 : 258, 14, ink, "Bold");
        if (route) word(row, "다음 질문", "→ 질문 " + (next + 1), 64, 12, green, "Medium", "RIGHT");
        if (popup) word(row, "이동", "›", 18, 17, muted, "Medium", "CENTER");
        else border(rect(row, "선택", 18, 18, white, 9));
      }
      options[type] = row;
    } else {
      const row = add(p, options[type].createInstance(), "선택지 " + (i + 1));
      const texts = row.findAllWithCriteria({ types: ["TEXT"] });
      const label = texts.find((n) => n.name === "내용");
      if (!label) throw Error("Option text missing");
      label.characters = s;
      ids.push(label.id);
      if (route) {
        const link = texts.find((n) => n.name === "다음 질문");
        if (!link) throw Error("Option link missing");
        link.characters = "→ 질문 " + (next + 1);
        ids.push(link.id);
      }
    }
  }
  function question(row, q, k) {
    const stage = group(row, "앱 화면", 382, 0, 16, popup ? "DCE2E8" : "F8FAFC", 20);
    stage.paddingTop = stage.paddingBottom = popup ? 40 : 20;
    const card = group(stage, popup ? "퀵 팝업" : "질문 " + (k + 1), 350, 10, 20, white, 20);
    border(card);
    word(
      card,
      "안내",
      popup ? "한 번만 골라 주세요" : "빠른 설문  " + (k + 1) + " / " + item.questions.length,
      310,
      13,
      green,
      "Bold",
    );
    word(card, "질문", q.text, 310, 18, ink, "Bold");
    word(
      card,
      "응답 방식",
      popup ? "하나를 누르면 바로 답변이 전송돼요." : "가장 필요한 한 가지를 골라 주세요.",
      310,
      13,
      muted,
      "Regular",
    );
    const choices = group(card, "선택지", 310, 8);
    choices.paddingTop = 6;
    choices.paddingBottom = 4;
    if (k === 0 && !popup) {
      for (const offset of [0, 2]) {
        const pair = group(choices, "선택지 " + (1 + offset) + "–" + (2 + offset), 310, 10, 0, null, 0, true);
        for (const i of [offset, offset + 1]) option(pair, q.options[i], i, q.next[i], true);
      }
    } else q.options.forEach((s, i) => option(choices, s, i, q.next[i]));
    if (popup) word(card, "건너뛰기", "지금은 건너뛰기", 310, 13, muted, "Medium", "CENTER");
    else {
      const actions = group(card, "설문 응답", 310, 10, 0, null, 0, true);
      actions.counterAxisAlignItems = "CENTER";
      word(actions, "건너뛰기", "건너뛰기", 92, 13, muted, "Medium", "CENTER");
      const button = group(actions, "선택 전", 208, 0, 0, "E4E8ED", 14);
      button.paddingTop = button.paddingBottom = 14;
      word(
        button,
        "응답",
        q.next.some((n) => n !== null) ? "다음" : "답변 보내기",
        208,
        14,
        muted,
        "Bold",
        "CENTER",
      );
    }
    word(
      card,
      "안내 문구",
      "응답은 혜택 기획에만 참고해요. 알림 설정은 그대로예요.",
      310,
      11,
      muted,
      "Regular",
      "CENTER",
    );
  }
  function banner(row) {
    const stage = group(row, "앱 화면", 382, 0, 16, "F8FAFC", 20);
    stage.paddingTop = stage.paddingBottom = 20;
    const card = group(stage, "홈 배너", 350, 12, 16, "F3F5F7", 20, true);
    card.counterAxisAlignItems = "CENTER";
    const copy = group(card, "설문 안내", 220, 6);
    const single = item.questions.length === 1;
    const tag = group(copy, "분류", single ? 86 : 72, 0, 0, "24996D", 8);
    tag.paddingTop = tag.paddingBottom = 4;
    word(tag, "설문 유형", single ? "한 문항 설문" : "빠른 설문", tag.width, 12, white, "Bold", "CENTER");
    word(copy, "제목", item.title, 220, 16, "09092A", "Bold");
    word(copy, "참여 문구", item.caption, 220, 12, muted);
    image(card, "앱 이미지", 86, 86);
  }

  // Build the replacement in a new child. Keep the previous contents until
  // the layout is complete. Never move or delete a designer’s copy.
  const host = dedicated ? prior : add(dock, figma.createFrame(), heading);
  if (!dedicated) {
    host.fills = [];
    host.clipsContent = false;
    host.x = 72;
    host.y = 185;
  }
  const shotWidth = preview ? Math.min(624, item.w) : 0;
  const columns = preview ? 2 : Math.min(3, item.questions.length + (popup ? 0 : 1));
  const width = preview ? shotWidth * 2 + 72 : 48 + columns * 382 + (columns - 1) * 20;
  const card = group(host, "실시간 미리보기", width, 20, 24, white, 24);
  card.x = 0;
  card.y = 0;
  try {
    word(card, "제목", heading, width - 48, 18, ink, "Bold");
    if (preview) {
      const row = group(card, "화면 비교", width - 48, 24, 0, null, 0, true);
      const h = Math.round((item.h * shotWidth) / item.w);
      for (const side of ["수정 전", "수정 후"]) {
        const col = group(row, side, shotWidth, 12);
        word(col, "구분", side, shotWidth, 14, side === "수정 전" ? muted : green);
        border(image(col, side, shotWidth, h, 14));
      }
    } else {
      const tiles = popup ? item.questions : [null, ...item.questions];
      let row;
      for (let i = 0; i < tiles.length; i++) {
        if (i % columns === 0) row = group(card, "앱 미리보기", width - 48, 20, 0, null, 0, true);
        if (tiles[i] === null) banner(row);
        else question(row, tiles[i], popup ? i : i - 1);
      }
    }
    const labels = card.findAllWithCriteria({ types: ["TEXT"] });
    if (
      !labels.length ||
      !labels.every((t) => t.width > 0 && t.fontName.family === family) ||
      card.height < 100
    )
      throw Error("Invalid text or geometry");
    // Place only this frame in the first available slot. Other cards and
    // manually added layers retain their original coordinates.
    const occupied = dock.children.filter((n) => n.id !== host.id && n.id !== data.placeholder && n.visible);
    const fits = (x, y) =>
      x >= 72 &&
      y >= 185 &&
      x + width <= 2784 &&
      occupied.every(
        (n) =>
          x >= n.x + n.width + 32 ||
          x + width + 32 <= n.x ||
          y >= n.y + n.height + 36 ||
          y + card.height + 36 <= n.y,
      );
    let spot = dedicated && fits(host.x, host.y) ? [host.x, host.y] : null;
    if (!spot) {
      const xs = [72, ...occupied.map((n) => Math.ceil(n.x + n.width + 32))].sort((a, b) => a - b);
      const ys = [185, ...occupied.map((n) => Math.ceil(n.y + n.height + 36))].sort((a, b) => a - b);
      for (const y of ys) {
        const x = xs.find((v) => fits(v, y));
        if (x !== undefined) {
          spot = [x, y];
          break;
        }
      }
    }
    if (!spot) throw Error("Preview area unavailable");
    host.resizeWithoutConstraints(width, Math.ceil(card.height));
    host.name = heading;
    host.x = spot[0];
    host.y = spot[1];
    ids.push(host.id);
  } catch (error) {
    if (dedicated) card.remove();
    else host.remove();
    throw error;
  }
  if (old) {
    ids.push(prior.id);
    removed.push(old.id);
    old.remove();
  }
  return result(host, card);
}
