import { arrow, card, screenMap } from "./flow.mjs";

const $ = (id) => document.getElementById(id);
const svg = (tag) => document.createElementNS("http://www.w3.org/2000/svg", tag);
const clamp = (x, a, b) => Math.max(a, Math.min(b, x));
const mobile = () => matchMedia("(max-width: 660px)").matches;

export function setupMap(pick, rescrub) {
  const box = $("mapWindow"),
    world = $("world"),
    route = $("route"),
    dialog = $("wideMap");
  const cards = new Map(),
    edges = new Map();
  let run,
    map,
    step,
    active,
    signature = "",
    visitsKey = "";
  let scale = 1,
    left = 0,
    top = 0,
    mode = "fit",
    showing = true;
  let changed = false;
  const width = () => box.clientWidth,
    height = () => box.clientHeight;
  const center = () => ({ x: width() / 2, y: height() / 2 });
  const visible = () => map && map.nodes.length && width() > 0 && height() > 0;
  const maxScale = 1.65;
  const narrow = () => width() > 0 && width() < 576;

  function fitScale() {
    const b = map.bounds;
    return Math.min(width() / (b.right - b.left), height() / (b.bottom - b.top), 1.25);
  }

  function paint() {
    if (!visible()) return;
    const b = map.bounds;
    // Leave a grip on the map even after a long pan.
    const margin = Math.min(76, width() / 4, height() / 4);
    left = clamp(left, margin - (b.right - 49) * scale, width() - margin - (b.left + 49) * scale);
    top = clamp(top, margin - (b.bottom - 64) * scale, height() - margin - (b.top + 52) * scale);
    world.style.transform = `translate(${left}px, ${top}px) scale(${scale})`;
    world.style.setProperty("--unit", clamp(1 / scale, 0.9, 3.6).toFixed(3));
    const tiny = scale < 0.255;
    world.classList.toggle("tiny", tiny);
    const size = clamp(6 / scale, 6, 32);
    for (const g of edges.values())
      g.lastChild.setAttribute("d", `M0 0 L-${size} -${size * 0.55} L-${size} ${size * 0.55}Z`);
    world.style.setProperty("--tiny-unit", Math.min(7.1, 1 / scale).toFixed(3));
    for (const b of cards.values()) {
      const text = tiny ? b.node.short : b.node.title;
      const name = b.querySelector(".nodeName");
      if (name.textContent !== text) name.textContent = text;
    }
    $("smaller").disabled = scale <= fitScale() + 0.0001;
    $("bigger").disabled = scale >= maxScale - 0.0001;
    $("fit").title = "전체 보기 · 현재 " + Math.round(scale * 100) + "%";
  }

  function contain(node) {
    if (!visible() || !node) return;
    const x = left + node.x * scale,
      y = top + node.y * scale;
    const w = (card.width / 2 + 16) * scale,
      h = (card.height / 2 + 38) * scale + 8;
    if (mode === "manual" && (x < w || x > width() - w || y < h || y > height() - h)) {
      left = width() / 2 - node.x * scale;
      top = height() / 2 - node.y * scale - 8;
      paint();
    }
  }

  function reframe() {
    if (!visible()) return;
    if (mode === "manual") {
      paint();
      return;
    }
    const b = map.bounds;
    scale = fitScale();
    left = width() / 2 - (scale * (b.left + b.right)) / 2;
    top = height() / 2 - (scale * (b.top + b.bottom)) / 2;
    paint();
  }

  function zoom(to, where = center()) {
    if (!visible()) return;
    const next = clamp(to, fitScale(), maxScale);
    if (next <= fitScale() + 0.0001) {
      mode = "fit";
      reframe();
      return;
    }
    left = where.x - (where.x - left) * (next / scale);
    top = where.y - (where.y - top) * (next / scale);
    scale = next;
    mode = "manual";
    paint();
  }

  function selectNode(node) {
    if (world.classList.contains("tiny") && !route.value && route.options.length > 2) {
      // On a phone the overview is a navigator. Keep the chosen path legible in one tap.
      route.value = node.key;
      mode = "fit";
      pick((node.visits.find((v) => !v.frame.success) || node.visits[0]).index);
      $("flow").scrollIntoView({ block: "nearest" });
      return;
    }
    if (active?.id === node.id) {
      $("zoom").click();
      return;
    }
    const first = node.visits.find((v) => !v.frame.success) || node.visits[0];
    pick(first.index);
    if (mobile() && !dialog.open) $("viewer").scrollIntoView({ block: "nearest" });
  }

  function addCard(node) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "mapCard";
    button.dataset.node = node.id;
    const img = document.createElement("img");
    img.alt = "";
    img.decoding = "async";
    img.draggable = false;
    img.addEventListener("error", () => button.classList.add("unavailable"));
    img.addEventListener("load", () => button.classList.remove("unavailable"));
    img.src = node.src;
    const name = document.createElement("span");
    name.className = "nodeName";
    const count = document.createElement("span");
    count.className = "nodeCount";
    count.setAttribute("aria-hidden", "true");
    button.append(img, name, count);
    button.onclick = () => selectNode(button.node);
    button.addEventListener("focus", () => {
      if (button.matches(":focus-visible")) contain(button.node);
    });
    $("screens").append(button);
    cards.set(node.id, button);
    return button;
  }

  function draw() {
    const visited = new Set();
    for (const node of map.nodes) {
      visited.add(node.id);
      const b = cards.get(node.id) || addCard(node);
      b.node = node;
      b.style.left = node.x + "px";
      b.style.top = node.y + "px";
      b.classList.toggle("problem", node.failed);
      b.querySelector(".nodeName").textContent = node.title;
      const count = b.querySelector(".nodeCount");
      count.hidden = node.visits.length < 2 && !node.failed;
      count.textContent = node.failed ? "!" : node.visits.length;
      const visits = node.visits.map((v) => Number(v.frame.nn)).join(", ") + "단계";
      b.title = node.label + " · " + visits + "\n" + node.visits.map((v) => v.frame.label).join("\n");
      b.setAttribute("aria-label", node.title + ", " + visits + (node.failed ? ", 확인 필요" : ""));
    }
    for (const [id, b] of cards) {
      if (!visited.has(id)) {
        b.remove();
        cards.delete(id);
      }
    }
    const fragment = document.createDocumentFragment();
    edges.clear();
    for (const link of map.links) {
      const group = svg("g"),
        path = svg("path"),
        tip = svg("path");
      group.setAttribute("class", "edge " + link.kind);
      group.dataset.key = link.key;
      group.dataset.from = link.from.id;
      group.dataset.to = link.to.id;
      path.setAttribute("d", arrow(link));
      tip.setAttribute("class", "arrowTip");
      const dir = Math.sign(link.to.x - link.from.x);
      const back = link.kind === "return";
      const x = link.to.x - (back ? 0 : dir * (card.width / 2 + 7));
      const y = link.to.y - (back ? card.height / 2 + 5 : 0);
      tip.setAttribute("transform", `translate(${x} ${y}) rotate(${back ? 90 : dir < 0 ? 180 : 0})`);
      group.append(path, tip);
      fragment.append(group);
      edges.set(link, group);
    }
    $("connections").replaceChildren(fragment);
    const n = map.nodes.length;
    $("mapEmpty").hidden = !!n;
    $("mapEmpty").textContent = $("pending").textContent;
    $("mapCount").textContent = n ? "화면 " + n + "개 · " + map.byStep.size + "단계" : "";
    $("splitKey").hidden = !map.links.some((link) => link.kind === "branch");
    $("backKey").hidden = !map.links.some((link) => link.kind === "return");
    $("mapKey").hidden = map.links.length === 0;
    for (const id of ["smaller", "bigger", "fit"]) $(id).disabled = !n;
  }

  function syncVisits() {
    const list = $("visits");
    const visits = active?.visits || [];
    list.hidden = visits.length < 2;
    const signature = (active?.id || "") + ":" + visits.map((v) => v.index).join("-");
    if (signature !== visitsKey) {
      visitsKey = signature;
      list.replaceChildren();
      if (!list.hidden) {
        for (const v of visits) {
          const b = document.createElement("button");
          b.textContent = Number(v.frame.nn) + "단계";
          b.title = v.frame.label;
          b.onclick = () => pick(v.index);
          b.dataset.index = v.index;
          list.append(b);
        }
      }
    }
    for (const b of list.children) b.setAttribute("aria-pressed", String(Number(b.dataset.index) === step));
  }

  function refresh(follow = false) {
    if (!run) return;
    const tag = [
      run.id,
      narrow(),
      route.value,
      run.status,
      run.checked,
      ...run.jobs.map((j) => j.status),
    ].join(":");
    const rebuild = tag !== signature;
    if (rebuild) {
      map = screenMap(run, route.value, narrow());
      signature = tag;
    }
    active = map.byStep.get(step);
    if (!active && route.value && step >= 0) {
      route.value = "";
      mode = "fit";
      return refresh();
    }
    if (rebuild) draw();
    const current = active?.key;
    for (const b of cards.values()) {
      const onPath = b.node.key === current || b.node.key === "start";
      b.classList.toggle("onPath", onPath);
      b.setAttribute("aria-pressed", String(b.node === active));
    }
    for (const [link, g] of edges) {
      g.classList.toggle("onPath", link.key === current);
      g.classList.toggle("current", link.index === step);
    }
    syncVisits();
    if (rebuild) reframe();
    if (!follow) contain(active);
  }

  function update(record, index, follow) {
    const reset = run?.id !== record.id;
    run = record;
    step = index;
    if (reset) {
      for (const b of cards.values()) b.remove();
      cards.clear();
      visitsKey = "";
      signature = "";
      mode = "fit";
      route.replaceChildren(new Option("모든 항목", ""));
      for (const j of run.jobs) route.append(new Option(j.label, j.key));
    }
    for (const opt of route.options) {
      const job = run.jobs.find((j) => j.key === opt.value);
      if (!job) continue;
      opt.disabled = !job.frames.length;
      opt.textContent = job.label + (job.status === "failed" ? " · 확인 필요" : "");
    }
    route.disabled = run.jobs.length < 2 || !run.checked;
    refresh(follow);
  }

  function setMode(flow) {
    showing = flow;
    $("showMap").setAttribute("aria-pressed", String(flow));
    $("showList").setAttribute("aria-pressed", String(!flow));
    $("flow").hidden = !flow;
    $("checks").hidden = flow;
    $("results").classList.toggle("asList", !flow);
    if (!flow && route.value) {
      route.value = "";
      mode = "fit";
      refresh();
    }
    rescrub();
    if (flow) {
      reframe();
      contain(active);
    }
  }
  $("showMap").onclick = () => setMode(true);
  $("showList").onclick = () => setMode(false);
  route.onchange = () => {
    const key = route.value;
    mode = "fit";
    if (key) {
      const path = screenMap(run, key);
      const first = path.nodes.find((n) => n.failed) || path.nodes[0];
      if (first) pick((first.visits.find((v) => !v.frame.success) || first.visits[0]).index);
    }
    refresh();
    reframe();
    rescrub();
  };

  $("fit").onclick = () => {
    if (route.value) {
      route.value = "";
      route.dispatchEvent(new Event("change"));
    }
    mode = "fit";
    reframe();
  };
  $("smaller").onclick = () => zoom(scale / 1.28);
  $("bigger").onclick = () => zoom(scale * 1.28);
  $("fullMap").onclick = () => {
    if (dialog.open) return dialog.close();
    dialog.append($("results"));
    const btn = $("fullMap");
    btn.title = "원래 크기로";
    btn.setAttribute("aria-label", "흐름 크게 보기 닫기");
    dialog.showModal();
    btn.focus({ preventScroll: true });
    mode = "fit";
    reframe();
  };
  dialog.onclose = () => {
    $("work").append($("results"));
    const btn = $("fullMap");
    btn.title = "크게 보기";
    btn.setAttribute("aria-label", "흐름 크게 보기");
    btn.focus({ preventScroll: true });
    mode = "fit";
    reframe();
  };
  function followLatest() {
    route.value = "";
    mode = "fit";
    signature = "";
  }

  // Keep the camera independent from incoming inspection events while someone explores.
  const fingers = new Map();
  let drag,
    pinching = false,
    blockPointerClick = false;
  function point(e) {
    const rect = box.getBoundingClientRect();
    return { x: e.clientX - rect.left, y: e.clientY - rect.top };
  }
  function touches() {
    const [a, b] = fingers.values();
    if (!b) return { ...a, distance: 0 };
    return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, distance: Math.hypot(a.x - b.x, a.y - b.y) };
  }
  function startDrag() {
    drag = { ...touches(), left, top, scale };
  }
  box.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || !visible()) return;
    if (!fingers.size) {
      changed = false;
      blockPointerClick = false;
    }
    fingers.set(e.pointerId, point(e));
    pinching = fingers.size > 1;
    if (pinching) blockPointerClick = true;
    startDrag();
  });
  box.addEventListener("pointermove", (e) => {
    if (!fingers.has(e.pointerId)) return;
    fingers.set(e.pointerId, point(e));
    const p = touches();
    const dx = p.x - drag.x,
      dy = p.y - drag.y;
    if (!pinching && !changed && Math.hypot(dx, dy) < 5) return;
    if (!box.hasPointerCapture(e.pointerId)) box.setPointerCapture(e.pointerId);
    changed = true;
    blockPointerClick = true;
    box.classList.add("dragging");
    const ratio = drag.distance > 0 ? p.distance / drag.distance : 1;
    scale = clamp(drag.scale * ratio, fitScale(), maxScale);
    left = p.x - ((drag.x - drag.left) * scale) / drag.scale;
    top = p.y - ((drag.y - drag.top) * scale) / drag.scale;
    mode = "manual";
    paint();
  });
  function end(e) {
    if (!fingers.delete(e.pointerId)) return;
    pinching = fingers.size > 1;
    if (fingers.size) startDrag();
    else box.classList.remove("dragging");
  }
  for (const event of ["pointercancel", "pointerup", "lostpointercapture"])
    box.addEventListener(event, end);
  box.addEventListener("pointerleave", (e) => {
    if (!box.hasPointerCapture(e.pointerId)) end(e);
  });
  box.addEventListener(
    "click",
    (e) => {
      if (blockPointerClick && e.detail !== 0) {
        e.preventDefault();
        e.stopPropagation();
      }
    },
    true,
  );
  box.addEventListener(
    "wheel",
    (e) => {
      if (!visible() || !(e.ctrlKey || e.metaKey || dialog.open)) return;
      e.preventDefault();
      zoom(scale * Math.exp(clamp(-e.deltaY * 0.008, -0.5, 0.5)), point(e));
    },
    { passive: false },
  );
  box.addEventListener("keydown", (e) => {
    if (!visible() || e.ctrlKey || e.metaKey || e.altKey) return;
    const delta = { ArrowLeft: [64, 0], ArrowRight: [-64, 0], ArrowUp: [0, 64], ArrowDown: [0, -64] }[
      e.key
    ];
    if (delta) {
      mode = "manual";
      left += delta[0];
      top += delta[1];
      paint();
    } else if (e.key === "+" || e.key === "=") zoom(scale * 1.28);
    else if (e.key === "-") zoom(scale / 1.28);
    else if (e.key === "0") $("fit").click();
    else return;
    e.preventDefault();
  });
  new ResizeObserver(() => {
    if (!showing || !run || !width()) return;
    mode = "fit";
    refresh();
    reframe();
  }).observe(box);
  function range() {
    if (!showing || !route.value || !map?.byStep.size) return null;
    return { first: Math.min(...map.byStep.keys()), count: map.byStep.size };
  }
  return { update, followLatest, range };
}
