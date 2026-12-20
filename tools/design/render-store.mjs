// Usage: node tools/design/render-store.mjs <input folder> <output folder>
// Uses native simulator captures of test data. No device credentials or network.
import assert from "node:assert/strict";
import { existsSync, readFileSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { homedir } from "node:os";
import { chromium } from "playwright";
import sharp from "sharp";
const mobile = resolve(dirname(fileURLToPath(import.meta.url)), "../../apps/mobile/assets");
const source = resolve(process.argv[2]);
const output = resolve(process.argv[3]);
const uri = (file, type = "image/png") => `data:${type};base64,${readFileSync(file).toString("base64")}`;
const bold = join(homedir(), "Library/Fonts/Pretendard-ExtraBold.otf");
const font = uri(
  process.env.STORE_FONT || (existsSync(bold) ? bold : join(mobile, "fonts/Pretendard-Bold.otf")),
  "font/otf",
);
const face = `@font-face{font-family:P;src:url(${font}) format('opentype');font-weight:800}`;
const logo = uri(join(mobile, "figma/vectors/logo.svg"), "image/svg+xml");
const icon = uri(join(mobile, "icon.png"));
const art = uri(join(source, "마지미_일러스트.png"));
const panels = [
  ["home", "맞춤혜택", "내게 맞는 혜택을", "<b>한눈에</b> 모아봐요"],
  ["reply", "비서", "필요한 혜택을", "<b>비서</b>에게 물어봐요"],
  ["explore", "지역", "<b>우리 동네</b> 혜택도", "쉽게 찾아요"],
  ["eligibility", "조건별대안", "조건이 안 맞으면", "<b>다른 혜택</b>을 찾아요"],
  ["remind", "마감알림", "<b>신청 마감일</b>을", "미리 알려드려요"],
  ["file", "서류보관함", "자주 쓰는 서류는", "<b>내 폰</b>에 모아둬요"],
];
const platforms = [
  ["iPhone_6.9", 1320, 2868, "ios"],
  ["iPhone_6.5", 1284, 2778, "ios"],
  ["Android", 1080, 1920, "android"],
];
const sprite = (i) =>
  `background:url("${art}") ${(i % 3) * 50}% ${i < 3 ? 0 : 100}% / 300% 200% no-repeat;mix-blend-mode:multiply;mask-image:linear-gradient(to bottom,transparent,#000 4%,#000 94%, transparent),linear-gradient(to right,transparent,#000 5%,#000 96%,transparent);mask-composite:intersect;`;
const browser = await chromium.launch();
const page = await browser.newPage({ deviceScaleFactor: 1 });
await page.route("**/*", (r) => r.abort());
const save = async (file, width, height, html) => {
  mkdirSync(dirname(file), { recursive: true });
  await page.setViewportSize({ width, height });
  await page.setContent(`<!doctype html><html lang="ko"><meta charset="utf-8"><style>${face}
  *{box-sizing:border-box}body{margin:0;isolation:isolate;font:800 40px/1.16 P,sans-serif;overflow:hidden;color:#101937}img{display:block}</style>${html}</html>`);
  const checks = await page.evaluate(async () => {
    await document.fonts.load("800 60px P", "마지미");
    await document.fonts.ready;
    await Promise.all(Array.from(document.images, (i) => i.decode()));
    const content = document.querySelector("h1"),
      mark = document.querySelector(".art");
    const overlaps =
      !!content && !!mark && content.getBoundingClientRect().right > mark.getBoundingClientRect().left + 32;
    return { ok: document.fonts.check("800 60px P"), overlaps };
  });
  assert(checks.ok && !checks.overlaps, "Check title in " + file);
  await page.screenshot({ path: file, omitBackground: false });
  const m = await sharp(file).metadata();
  assert(
    m.width === width && m.height === height && !m.hasAlpha && m.space === "srgb" && m.format === "png",
    file,
  );
};
const imagePath = (name, i) => join(output, name, `0${i + 1}_${panels[i][1]}.png`);
try {
  for (const [name, width, height, platform] of platforms) {
    const android = platform === "android";
    for (let i = 0; i < panels.length; i++) {
      const [raw, , first, second] = panels[i];
      const screen = uri(join(source, platform, raw + ".png"));
      const scale = width / 1320,
        H = height / scale;
      const phoneTop = android ? 483 : 496;
      const deviceWidth = android ? 1014 : 1064;
      await save(
        imagePath(name, i),
        width,
        height,
        `<style>
        main{width:1320px;height:${H}px;transform-origin:0 0;transform:scale(${scale});position:relative;
          isolation:isolate;overflow:hidden;background:#fff;color:#191f28}
        h1{position:absolute;left:118px;top:${android ? 98 : 110}px;margin:0;width:max-content;
          font:800 111px/1.21 P;letter-spacing:-.052em;white-space:nowrap}
        b{color:#07966c;font-weight:inherit}
        .art{width:306px;height:306px;position:absolute;right:81px;top:${android ? 85 : 94}px;${sprite(i)}}
        .phone{position:absolute;top:${phoneTop}px;left:50%;transform:translateX(-50%);width:${deviceWidth}px;
          background:#fff;border-radius:${android ? 80 : 127}px;padding:12px;
          border:3px solid #e6e9ec;box-shadow:0 38px 95px -22px #243b5122,0 6px 24px #14284109}
        .glass{border-radius:${android ? 65 : 112}px;overflow:hidden;outline:2px solid #f3f4f6}
        .glass img{width:100%}
      </style><main><h1>${first}<br>${second}</h1><div class="art"></div>
        <div class="phone"><div class="glass"><img src="${screen}"></div></div></main>`,
      );
    }
    console.log(name, width, height, "OK");
  }
  await save(
    join(output, "Google_Play", "앱_아이콘.png"),
    512,
    512,
    `<img width="512" height="512" src="${icon}">`,
  );
  await save(
    join(output, "Google_Play", "그래픽_이미지.png"),
    1024,
    500,
    `<style>
    html{background:white}body{position:relative;background:white;height:500px}
    .mark{width:178px;margin:0 0 39px}
    .pitch{position:absolute;left:97px;top:108px;color:#191f28;font-size:65px;letter-spacing:-3.6px;line-height:1.21}
    .gift{position:absolute;top:59px;right:69px;width:380px;height:380px;${sprite(0)}}
  </style><div class="pitch"><img class="mark" src="${logo}">내게 맞는 혜택을<br>한눈에 모아봐요</div><div class="gift"></div>`,
  );
  for (let [name, width, height] of [platforms[0], platforms[2]]) {
    const tileWidth = 456,
      tileHeight = Math.round((tileWidth * height) / width);
    await save(
      join(output, name === "Android" ? "안드로이드_한눈에.png" : "아이폰_한눈에.png"),
      3 * tileWidth + 104,
      2 * tileHeight + 84,
      `<style>body{display:grid;gap:20px;grid-template-columns:repeat(3,${tileWidth}px);padding:32px;background:#fff}img{width:${tileWidth}px;height:${tileHeight}px;border-radius:18px;box-shadow:0 0 0 1px #1019370c}</style>${panels.map((_, i) => `<img src="${uri(imagePath(name, i))}">`).join("")}`,
    );
  }
} finally {
  await browser.close();
}
