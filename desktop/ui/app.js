// The panel. A port of ListView.swift and UsageView.swift. The Rust side owns the data;
// this file only draws it and keeps the short-lived animation state (Done, arrivals).
"use strict";

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const FOOTER = 34;
const ARRIVAL_INTERVAL = 420;
const reduceMotion = matchMedia("(prefers-reduced-motion: reduce)");

const $ = (id) => document.getElementById(id);
const panel = $("panel"), scroll = $("scroll"), groups = $("groups"), menu = $("menu");

let state = null;
let maxHeight = 800;
let edge = "bottom";
let reviewCount = 12;
let finishing = [];          // { row, group } of rows playing the Done animation
let pending = new Set();     // running rows held back so a batch arrives one at a time
let arrivalTimers = [];
let knownKeys = null;        // keys in the last state, for spotting arrivals
let lastHeight = 0;
let trackingOpen = false;
const rowCache = new Map();  // key -> { sig, el }, so rows that didn't change keep their element

// MARK: Formatting

function isToday(date) {
  const now = new Date();
  return date.getFullYear() === now.getFullYear() && date.getMonth() === now.getMonth() && date.getDate() === now.getDate();
}
const timeFormat = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
const dayFormat = new Intl.DateTimeFormat(undefined, { weekday: "short" });
const dayTimeFormat = new Intl.DateTimeFormat(undefined, { weekday: "short", hour: "numeric", minute: "2-digit" });

/** "17:00" today, "Tue" on another day. */
function resetDay(seconds) {
  const d = new Date(seconds * 1000);
  return isToday(d) ? timeFormat.format(d) : dayFormat.format(d);
}
/** "17:00" today, "Tue 07:59" on another day. */
function shortTime(seconds) {
  const d = new Date(seconds * 1000);
  return isToday(d) ? timeFormat.format(d) : dayTimeFormat.format(d);
}
function shortDuration(interval) {
  const minutes = Math.floor(Math.max(0, interval) / 60);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)}h`;
  return `${Math.floor(minutes / (24 * 60))}d`;
}
function detailOf(row) {
  const reason = row.state.kind === "needsYou" ? row.state.reason : null;
  if (reason && reason.kind === "limit" && reason.resets != null) return `Usage limit until ${shortTime(reason.resets)}`;
  return row.detail;
}
function windowParts(w) {
  return w.hasReset ? ["reset"] : w.resetsAt != null ? [resetDay(w.resetsAt)] : [];
}
function codexDetail(g) {
  const main = g.main;
  const parts = [main.name ? `${main.name} left` : "Left", ...windowParts(main)];
  if (g.secondary) parts.push(`${g.secondary.name} ${g.secondary.left}% left`);
  return parts.join(" · ");
}
function claudeDetail(g) {
  if (g.limitedUntil != null) return `Limited until ${shortTime(g.limitedUntil)}`;
  if (!g.main) return "No limit hit";
  return [`${g.main.name} left`, ...windowParts(g.main)].join(" · ");
}

// MARK: Building blocks

function el(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text != null) e.textContent = text;
  return e;
}
const SVG = "http://www.w3.org/2000/svg";
function svg(markup, size, className) {
  const e = document.createElementNS(SVG, "svg");
  e.setAttribute("width", size);
  e.setAttribute("height", size);
  e.setAttribute("aria-hidden", "true");
  if (className) e.setAttribute("class", className);
  e.innerHTML = markup;
  return e;
}
function checkIcon(size, weight = 1.9) {
  const s = svg(`<path d="M5 12L9 16L19 6" stroke-width="${weight}"/>`, size, "check");
  s.setAttribute("viewBox", "0 0 24 24");
  return s;
}
function branchIcon() {
  const s = svg(
    `<circle cx="4.25" cy="3.25" r="1.5"/><circle cx="11.75" cy="3.25" r="1.5"/><circle cx="4.25" cy="12.75" r="1.5"/>` +
    `<path d="M4.25 4.75V11.25M11.75 4.75V6Q11.75 7.75 10 7.75H6Q4.25 7.75 4.25 9.5" />`, 11, "branch");
  s.setAttribute("viewBox", "0 0 16 16");
  s.setAttribute("stroke-width", "1.5");
  s.dataset.ink = "branch";
  return s;
}
function spinner(spinning) {
  // 0.75 of the box, line 2.4/24 of it, a quarter arc from the top.
  const r = 4.5, c = 2 * Math.PI * r;
  const s = svg(
    `<circle class="track" cx="6" cy="6" r="${r}" stroke-width="1.2"/>` +
    `<g class="turn"><circle class="arc" cx="6" cy="6" r="${r}" stroke-width="1.2" ` +
    `stroke-dasharray="${c / 4} ${c}" transform="rotate(-90 6 6)"/></g>`, 12, "spinner" + (spinning ? " spinning" : ""));
  s.setAttribute("viewBox", "0 0 12 12");
  return s;
}
function gauge(g) {
  const box = el("div", "gauge");
  const lit = Math.round(Math.min(Math.max(g.fill, 0), 1) * 36);
  let ticks = "";
  for (let i = 0; i < 36; i++) {
    const a = (i / 36) * 2 * Math.PI, dx = Math.sin(a), dy = -Math.cos(a);
    const on = i < lit;
    const color = on ? "#E4E6E9" : g.full ? "rgba(208,66,60,.45)" : "#2E353E";
    ticks += `<line x1="${32 + dx * 24}" y1="${32 + dy * 24}" x2="${32 + dx * 30}" y2="${32 + dy * 30}" ` +
      `stroke="${color}" stroke-width="${on ? 2.8 : 2.6}" stroke-linecap="round"/>`;
  }
  const s = svg(ticks, 30);
  s.setAttribute("viewBox", "0 0 64 64");
  box.append(s);
  if (g.left != null) {
    const n = el("span", null, String(g.left));
    n.setAttribute("aria-label", `${g.left} percent left`);
    box.append(n);
  }
  return box;
}
function usageItem(title, detail, g, fixed) {
  const item = el("div", "usage-item" + (g.full ? " alert" : "") + (fixed ? " fixed" : ""));
  const text = el("div", "usage-text");
  text.append(el("div", "usage-title", title), el("div", "usage-detail", detail));
  item.append(gauge(g), text);
  return item;
}
function groupLabel(title, icon) {
  const label = el("div", "group-label");
  label.setAttribute("role", "heading");
  label.setAttribute("aria-level", "2");
  const box = el("span", "icon");
  box.setAttribute("aria-hidden", "true");
  box.append(icon);
  label.append(box, el("span", null, title));
  return label;
}

// MARK: Rows

function rowElement(row, style, confirmed, now) {
  const detail = detailOf(row);
  const e = el("div", `row ${style}` + (confirmed ? " confirmed" : ""));
  e.dataset.key = row.key;

  const hit = el("button", "hit");
  hit.title = [row.title, detail, row.branch && `Branch: ${row.branch}`].filter(Boolean).join("\n");
  hit.setAttribute("aria-label", [row.title, detail, row.source, row.branch && `branch ${row.branch}`].filter(Boolean).join(", "));
  if (row.canOpen) {
    hit.setAttribute("aria-description", row.hasLink ? `Opens this session in ${row.app}` : `Opens ${row.app}`);
    hit.addEventListener("click", () => invoke("open_row", { key: row.key }));
  } else {
    // Started in a terminal or another app: Watcher reports it, but has nothing to open.
    e.classList.add("report-only");
    hit.setAttribute("aria-description", "Watcher can only report this session");
  }
  if (confirmed) { hit.tabIndex = -1; e.setAttribute("aria-hidden", "true"); }

  const fg = el("div", "fg");
  const text = el("div", "text");
  const title = el("div", "line title", row.title);
  title.dataset.ink = "text";
  text.append(title);
  if (detail) {
    const d = el("div", "line detail", detail);
    d.dataset.ink = "text";
    text.append(d);
  }
  const sourceLine = el("div", "sourceline" + (detail ? "" : " tight"));
  const source = el("span", "line source", row.source);
  source.dataset.ink = "text";
  sourceLine.append(source);
  if (row.branch) {
    const b = el("span", "branchline");
    const name = el("span", "name", row.branch);
    name.dataset.ink = "text";
    name.dataset.full = row.branch;
    b.append(branchIcon(), name);
    sourceLine.append(b);
  }
  text.append(sourceLine);

  const side = el("div", "side");
  const age = el("div", "age", shortDuration(now - row.since));
  age.dataset.ink = "text";
  age.dataset.since = row.since;
  side.append(age);
  if (row.canBeDone) {
    const key = el("button", "key" + (confirmed ? " on" : ""));
    key.setAttribute("aria-label", `Mark ${row.title} done`);
    key.append(el("span", "word", "Done"));
    key.append(checkIcon(17, 2.4));
    if (confirmed) key.dataset.ink = "key";
    key.addEventListener("click", (event) => { event.stopPropagation(); markDone(row, style); });
    side.append(key);
  }
  fg.append(text, side);
  e.append(hit, fg);
  return e;
}

/** A model sitting in a local runner. There's no session behind it, so it only reports. */
function loadedRow(m) {
  const e = el("div", "row quiet loaded-row");
  e.setAttribute("role", "group");
  const source = [m.runner, m.detail].filter(Boolean).join(" · ");
  e.setAttribute("aria-label", `${m.name}, ${source}`);
  const fg = el("div", "fg");
  const text = el("div", "text");
  text.append(el("div", "line title", m.name));
  const line = el("div", "sourceline tight");
  line.append(el("span", "line source", source));
  text.append(line);
  fg.append(text);
  e.append(fg);
  return e;
}
function chipIcon() {
  const s = svg(`<rect x="2.5" y="2.5" width="7" height="7" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.2"/>` +
    `<path d="M4.5 1v1.5M7.5 1v1.5M4.5 9.5V11M7.5 9.5V11M1 4.5h1.5M1 7.5h1.5M9.5 4.5H11M9.5 7.5H11" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/>`, 12, "chip");
  s.setAttribute("viewBox", "0 0 12 12");
  s.style.color = "var(--quiet-title)";
  return s;
}

// Reuses a row's element when nothing about it changed, so hovering and animations carry on.
function rowFor(row, style, confirmed, now) {
  const sig = JSON.stringify([row, style, confirmed]);
  const cached = rowCache.get(row.key);
  if (cached && cached.sig === sig) return cached.el;
  const e = rowElement(row, style, confirmed, now);
  rowCache.set(row.key, { sig, el: e });
  return e;
}

// Branches often share a prefix, so keep both ends.
function truncateMiddle(node) {
  const full = node.dataset.full;
  node.textContent = full;
  if (node.scrollWidth <= node.clientWidth) return;
  let keep = full.length - 1;
  while (keep > 1) {
    const head = Math.ceil(keep / 2), tail = Math.floor(keep / 2);
    node.textContent = full.slice(0, head) + "…" + (tail ? full.slice(-tail) : "");
    if (node.scrollWidth <= node.clientWidth) return;
    keep--;
  }
}

// MARK: Model

/** The live lists, with rows playing the Done animation kept in place. */
function displayed() {
  const lists = { needsYou: [...state.needsYou], ready: [...state.ready], running: [...state.running] };
  for (const f of finishing) {
    const list = lists[f.group];
    if (list.some((r) => r.key === f.row.key)) continue;
    list.push(f.row);
    list.sort((a, b) => b.since - a.since);
  }
  lists.running = lists.running.filter((r) => !pending.has(r.key));
  return lists;
}

/** Holds back all but the oldest new running session, then reveals the rest 420ms apart. */
function noteArrivals(next) {
  const keys = new Set([...next.needsYou, ...next.ready, ...next.running].map((r) => r.key));
  if (knownKeys && !reduceMotion.matches) {
    const fresh = next.running.filter((r) => !knownKeys.has(r.key)).sort((a, b) => a.since - b.since);
    arrivalTimers.forEach(clearTimeout);
    arrivalTimers = [];
    pending = new Set(fresh.slice(1).map((r) => r.key));
    // Bound the delay for a large batch to two intervals.
    fresh.slice(1, 3).forEach((r, index) => {
      arrivalTimers.push(setTimeout(() => {
        if (index === 0) pending.delete(r.key); else pending.clear();
        render();
      }, ARRIVAL_INTERVAL * (index + 1)));
    });
    for (const r of fresh) arriving.add(r.key);
  }
  knownKeys = keys;
}
const arriving = new Set();

// MARK: Rendering

function render() {
  if (!state) return;
  const now = Date.now() / 1000;
  const model = displayed();
  const finishingKeys = new Set(finishing.map((f) => f.row.key));
  const fragment = document.createDocumentFragment();

  const { codex, claude } = state.usage;
  if (codex || claude) {
    const usage = el("div", "usage rule-below");
    if (codex) usage.append(usageItem("Codex", codexDetail(codex), codex, false));
    if (claude) usage.append(usageItem("Claude", claudeDetail(claude), claude, !claude.main));
    fragment.append(usage);
  }

  const empty = !model.needsYou.length && !model.ready.length && !model.running.length;
  if (state.notices.length) {
    const notice = el("div", "notice" + (state.hasWarning ? " warning" : ""));
    const icon = state.hasWarning
      ? svg(`<path d="M6.13 1.6a1 1 0 0 1 1.74 0l5.48 9.6A1 1 0 0 1 12.48 12.7H1.52a1 1 0 0 1-.87-1.5Z" fill="#F5C675"/>` +
          `<path d="M7 5v3.2" stroke="#2A2416" stroke-width="1.4" stroke-linecap="round"/><circle cx="7" cy="10.3" r=".8" fill="#2A2416"/>`, 14)
      : svg(`<circle cx="7" cy="7" r="5.8" fill="none" stroke="#C4C4C8" stroke-width="1.2"/>` +
          `<path d="M7 6.3v3.6" stroke="#C4C4C8" stroke-width="1.3" stroke-linecap="round"/><circle cx="7" cy="4.3" r=".8" fill="#C4C4C8"/>`, 14);
    icon.setAttribute("viewBox", "0 0 14 14");
    notice.append(icon, el("span", null, state.notices.join("\n")));
    fragment.append(notice);
  } else if (empty) {
    fragment.append(el("div", "empty", "Nothing needs you"));
  }

  if (model.needsYou.length) {
    const g = el("section", "group needs" + (model.ready.length ? "" : " alone"));
    const lamp = el("span", "lamp");
    g.append(groupLabel("Needs you", lamp));
    for (const row of model.needsYou) g.append(rowFor(row, "card", finishingKeys.has(row.key), now));
    fragment.append(g);
  }
  if (model.ready.length) {
    const g = el("section", "group ready" + (model.needsYou.length ? "" : " first"));
    const icon = checkIcon(14);
    icon.style.color = "var(--quiet-title)";
    g.append(groupLabel("Ready for review", icon));
    const rows = el("div", "rows");
    for (const row of model.ready.slice(0, reviewCount)) rows.append(rowFor(row, "plain", finishingKeys.has(row.key), now));
    if (model.ready.length > reviewCount) {
      const more = el("button", "more", `Show earlier reviews (${model.ready.length - reviewCount} left)`);
      more.addEventListener("click", () => { reviewCount += 24; render(); });
      rows.append(more);
    }
    g.append(rows);
    fragment.append(g);
  }
  if (model.running.length) {
    const first = !model.needsYou.length && !model.ready.length;
    const g = el("section", "group running" + (first ? " first" : " rule-above"));
    g.append(groupLabel("Running", spinner(state.runningCount > 0)));
    const rows = el("div", "rows");
    for (const row of model.running) {
      const e = rowFor(row, "quiet", false, now);
      if (arriving.has(row.key)) {
        arriving.delete(row.key);
        e.classList.remove("arrive");
        void e.offsetWidth;
        e.classList.add("arrive");
      }
      rows.append(e);
    }
    g.append(rows);
    fragment.append(g);
  }
  if (state.localModels && state.localModels.length) {
    const g = el("section", "group loaded" + (empty ? " first" : " rule-above"));
    g.append(groupLabel("Loaded models", chipIcon()));
    const rows = el("div", "rows");
    for (const m of state.localModels) rows.append(loadedRow(m));
    g.append(rows);
    fragment.append(g);
  }

  groups.replaceChildren(fragment);
  // Forget elements for rows that left.
  const shown = new Set([...model.needsYou, ...model.ready, ...model.running].map((r) => r.key));
  for (const key of rowCache.keys()) if (!shown.has(key)) rowCache.delete(key);
  groups.querySelectorAll(".branchline .name").forEach(truncateMiddle);

  // Footer
  const undo = $("undo");
  undo.hidden = !state.undoable;
  menu.querySelector('[data-action="sound"]').setAttribute("aria-checked", String(state.sound));
  menu.querySelector('[data-action="sound"] .tick').textContent = state.sound ? "✓" : "";

  if (trackingOpen) renderTracking();
  layout();
}

// MARK: Tracking

const TRACKING_HEAD = 44;

function switchRow(item, kind) {
  const b = el("button", "switch-row");
  b.setAttribute("role", "switch");
  b.setAttribute("aria-checked", String(item.on));
  b.dataset.kind = kind;
  b.dataset.id = item.id;
  const text = el("span", "switch-text");
  text.append(el("span", "switch-label", item.label), el("span", "switch-detail", item.detail));
  const track = el("span", "track");
  track.setAttribute("aria-hidden", "true");
  track.append(el("span", "knob"));
  b.append(text, track);
  return b;
}

function renderTracking() {
  const body = $("tracking-body");
  // Keep focus on the same switch across redraws.
  const focused = document.activeElement && document.activeElement.closest(".switch-row");
  const focusKey = focused ? `${focused.dataset.kind}:${focused.dataset.id}` : null;
  const t = state.tracking;
  const fragment = document.createDocumentFragment();

  const apps = el("section", "tracking-group");
  apps.append(el("h2", "tracking-label", "Apps"));
  for (const s of t.sources) apps.append(switchRow(s, "source"));
  fragment.append(apps);

  const models = el("section", "tracking-group rule-above");
  models.append(el("h2", "tracking-label", "Models"));
  if (t.models.length) for (const m of t.models) models.append(switchRow(m, "model"));
  else models.append(el("p", "tracking-empty", "Models appear here once an agent uses one."));
  models.append(el("p", "tracking-note", "Turning a model off hides every session that uses it."));
  fragment.append(models);

  body.replaceChildren(fragment);
  if (focusKey) {
    const [kind, id] = [focusKey.slice(0, focusKey.indexOf(":")), focusKey.slice(focusKey.indexOf(":") + 1)];
    const again = [...body.querySelectorAll(".switch-row")].find((b) => b.dataset.kind === kind && b.dataset.id === id);
    if (again) again.focus();
  }
}

$("tracking-body").addEventListener("click", (event) => {
  const b = event.target.closest(".switch-row");
  if (!b) return;
  event.stopPropagation();
  const on = b.getAttribute("aria-checked") !== "true";
  // Flip right away; the next state from Watcher confirms it.
  b.setAttribute("aria-checked", String(on));
  const args = b.dataset.kind === "source" ? { source: b.dataset.id, model: null, on } : { source: null, model: b.dataset.id, on };
  invoke("set_tracking", args);
});

function openTracking() {
  trackingOpen = true;
  $("tracking").hidden = false;
  scroll.hidden = true;
  $("footer").hidden = true;
  $("tracking-scroll").scrollTop = 0;
  renderTracking();
  layout();
  $("tracking-back").focus();
}
function closeTracking() {
  if (!trackingOpen) return;
  trackingOpen = false;
  $("tracking").hidden = true;
  scroll.hidden = false;
  $("footer").hidden = false;
  render();
  $("settings").focus();
}
$("tracking-back").addEventListener("click", (event) => { event.stopPropagation(); closeTracking(); });

/** Fits the list to the screen and tells the window how tall to be. */
function layout() {
  const ts = $("tracking-scroll");
  ts.style.maxHeight = `${maxHeight - TRACKING_HEAD}px`;
  ts.classList.toggle("overflows", trackingOpen && $("tracking-body").scrollHeight > maxHeight - TRACKING_HEAD + 0.5);
  const limit = maxHeight - FOOTER;
  scroll.style.maxHeight = `${limit}px`;
  scroll.classList.toggle("overflows", groups.scrollHeight > limit + 0.5);
  let height = panel.getBoundingClientRect().height;
  if (!menu.hidden) {
    // The menu may hang past the panel. Leave room for it in the window.
    const button = $("settings").getBoundingClientRect(), box = panel.getBoundingClientRect();
    const need = menu.offsetHeight + 4;
    const overflow = edge === "bottom" ? need - (button.top - box.top) : need - (box.bottom - button.bottom);
    height += Math.max(0, overflow);
  }
  height = Math.ceil(height);
  if (height !== lastHeight) {
    lastHeight = height;
    invoke("resize", { height });
  }
  if (!menu.hidden) placeMenu();
}

function updateAges() {
  const now = Date.now() / 1000;
  groups.querySelectorAll(".age").forEach((a) => { a.textContent = shortDuration(now - Number(a.dataset.since)); });
}

// MARK: Actions

function markDone(row, style) {
  const group = style === "card" ? "needsYou" : "ready";
  if (!reduceMotion.matches) {
    finishing.push({ row, group });
    render();
    const e = groups.querySelector(`.row[data-key="${CSS.escape(row.key)}"]`);
    setTimeout(() => { if (e && e.isConnected) Dissolve.run(e); }, Dissolve.CHECK_TIME);
    // Start closing the gap as the last specks fade.
    setTimeout(() => {
      finishing = finishing.filter((f) => f.row.key !== row.key);
      render();
    }, Dissolve.CHECK_TIME + Dissolve.DURATION * 0.9);
  }
  invoke("mark_done", { key: row.key, since: row.since });
}

$("undo-button").addEventListener("click", () => {
  if (state && state.undoable) finishing = finishing.filter((f) => f.row.key !== state.undoable.key);
  invoke("undo_done");
});

// MARK: Settings menu

function placeMenu() {
  const button = $("settings").getBoundingClientRect();
  const stage = $("stage").getBoundingClientRect();
  const box = panel.getBoundingClientRect();
  menu.style.left = `${Math.min(button.right, box.right) - menu.offsetWidth - stage.left}px`;
  menu.style.top = edge === "bottom"
    ? `${button.top - menu.offsetHeight - 4 - stage.top}px`
    : `${button.bottom + 4 - stage.top}px`;
}
function openMenu() {
  menu.hidden = false;
  $("settings").setAttribute("aria-expanded", "true");
  layout();
  placeMenu();
  menu.querySelector("button").focus();
}
function closeMenu() {
  if (menu.hidden) return;
  menu.hidden = true;
  $("settings").setAttribute("aria-expanded", "false");
  layout();
}
$("settings").addEventListener("click", (event) => {
  event.stopPropagation();
  menu.hidden ? openMenu() : closeMenu();
});
menu.addEventListener("click", (event) => {
  event.stopPropagation();
  const item = event.target.closest("button");
  if (!item) return;
  const action = item.dataset.action;
  closeMenu();
  if (action === "sound") invoke("set_sound", { on: !state.sound });
  else if (action === "preview") invoke("preview_sound");
  else if (action === "tracking") openTracking();
  else if (action === "again") { finishing = []; invoke("show_done_again"); }
  else if (action === "quit") invoke("quit");
});
menu.addEventListener("keydown", (event) => {
  const items = [...menu.querySelectorAll("button")];
  const i = items.indexOf(document.activeElement);
  if (event.key === "ArrowDown") { items[(i + 1) % items.length].focus(); event.preventDefault(); }
  if (event.key === "ArrowUp") { items[(i - 1 + items.length) % items.length].focus(); event.preventDefault(); }
});

// Clicks outside the panel land on the transparent margin: treat them as clicks outside.
document.addEventListener("click", (event) => {
  if (!menu.hidden) return closeMenu();
  if (!panel.contains(event.target)) invoke("hide_panel");
});
document.addEventListener("keydown", (event) => {
  if (event.key !== "Escape") return;
  if (!menu.hidden) { closeMenu(); $("settings").focus(); }
  else if (trackingOpen) closeTracking();
  else invoke("hide_panel");
});

// MARK: Events from Watcher

function apply(next) {
  noteArrivals(next);
  state = next;
  render();
}

listen("open", async ({ payload }) => {
  maxHeight = payload.maxHeight;
  edge = payload.edge;
  document.body.classList.remove("shown", "edge-top", "edge-bottom");
  document.body.classList.add(`edge-${edge}`);
  reviewCount = 12;
  finishing = [];
  menu.hidden = true;
  trackingOpen = false;
  $("tracking").hidden = true;
  scroll.hidden = false;
  $("footer").hidden = false;
  lastHeight = 0;
  scroll.scrollTop = 0;
  const next = await invoke("get_state");
  knownKeys = null;   // Nothing "arrives" when the panel opens.
  apply(next);
});
listen("shown", () => document.body.classList.add("shown"));
listen("closed", () => {
  document.body.classList.remove("shown");
  closeMenu();
});
listen("state", ({ payload }) => apply(payload));

// Ages are in whole minutes, so twice a minute keeps them right.
setInterval(updateAges, 30_000);
invoke("get_state").then((s) => { state = s; knownKeys = null; noteArrivals(s); render(); });
