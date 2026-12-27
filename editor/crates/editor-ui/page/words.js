// The transcript as a document: it has a cursor, words are selected and deleted as in any text
// editor, and what goes is struck out where it was said (L7).
import { button, el, state } from "/app.js";
import { clock } from "/draw.js";
import { name, paragraphs, set } from "/lines.js";
import { goes } from "/pass.js";
import { stateOf } from "/scores.js";

const WORDS = 120; // a part with more words than this is folded, down to the ones at either end
const ENDS = 45;

let box = null; // the document while it is on the page
let caret = null; // the cursor
let menu = null; // what a right click offers
let act = {}; // what the tab does: {cut, shift, drop, back, moved, menu, ear}
let all = []; // every word: [track, text, start, end], in the order they start
let nodes = []; // and what shows it
let marks = []; // what becomes of each: "", "gone", "maybe" or "small"
let turns = []; // the paragraphs: {from, to, ear}, with the button that shows what was heard
let flags = []; // the markers in the text
let small = new Map(); // the small cut that a word goes with
let lit = new Set(); // the words that are being said
let plain = new Set(); // the words that a cut takes, while it plays as recorded
let sel = null; // from where to where is selected: {anchor, focus, side}. A place is before the word
// with that number, and the cursor is shown beside the word after it, or before it if side is -1.
let part = null; // the part on screen, with its edges as they are shown
let fold = null; // the words of it that are folded, as first and last place
let whole = false; // whether they were asked for
let still = false; // whether the person looks around, so that it does not follow what is said
let scrolled = 0; // where it was last scrolled to by itself
let seen = [0, 0]; // the words that the tracks show, as first place and the one after the last
let shining = null; // the word that is pointed at on the tracks

const project = () => state.project;
const middle = ([, , a, b]) => (a + b) / 2;
const isOut = (p) => p.choice === "cut" || p.choice === "outtake";

// The first word that starts at `t` or later.
function since(t) {
  let [lo, hi] = [0, all.length];
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (all[mid][2] < t) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

// ---- the page

export function start(node, doing) {
  box = node;
  act = doing;
  [all, nodes, marks, turns, flags, lit, sel, part, fold, whole] = [[], [], [], [], [], new Set(), null, null, null, false];
  [still, scrolled, seen, shining] = [false, 0, [0, 0], null];
  caret = el("i", { id: "caret", hidden: true });
  menu = el("div", { id: "menu", role: "menu", hidden: true });
  listen();
}
export function stop() {
  box = null;
  sel = null;
}

// Lays out everything that is said, a paragraph for each turn (L8).
export function fill(words) {
  all = words.sort((x, y) => x[2] - y[2]);
  nodes = all.map(([, text], i) => {
    const node = el("span", { class: "word" }, text);
    node.dataset.i = i;
    return node;
  });
  marks = all.map(() => "");
  const laid = paragraphs(all);
  turns = laid.map((turn, i) => {
    // Until its last word ends, as the silence after that need not be heard.
    const next = laid[i + 1]?.start ?? project().length;
    const to = Math.max(turn.start + 0.1, ...all.slice(since(turn.start), since(next)).map((word) => word[3]));
    const ear = button("", () => act.ear(turn.start, to), { class: "ear", tabIndex: -1 });
    return { from: turn.start, to, ear };
  });
  const lines = laid.map((turn, i) =>
    el("p", {}, turns[i].ear, el("span", { class: "soft" }, clock(turn.start)), " ", name(turn.track), " ", ...set(all, turn, (i) => nodes[i])),
  );
  if (!lines.length) lines.push(el("p", { class: "soft" }, "Nothing is said in this episode."));
  box.replaceChildren(...lines, caret);
  document.body.append(menu);
}

// Shows how much of each paragraph was listened to, as `share(from, to)` says, from 0 to 1.
export function heard(share) {
  for (const { from, to, ear } of turns) {
    const much = Math.round(share(from, to) * 100);
    if (ear.dataset.much === String(much)) continue;
    ear.dataset.much = much;
    ear.style.setProperty("--much", `${much}%`);
    ear.title = `${much === 100 ? "Heard" : much ? `${much}% heard` : "Unheard"}. Click to change.`;
    ear.setAttribute("aria-label", ear.title);
  }
}

// Shows the markers, which are at these moments and say this.
export function flag(notes) {
  flags.forEach((n) => n.remove());
  flags = [];
  for (const [t, text, on] of notes) {
    const word = nodes[Math.min(since(t - 0.01), nodes.length - 1)];
    if (!word) return;
    flags.push(el("span", { class: "flag", title: [on, text || "Marker"].filter(Boolean).join(": ") }, "\u2691"));
    word.before(flags.at(-1));
  }
}

// Shows what goes and what may go, as the project is now. `now` is the part on screen.
// `still` keeps the words where they are, so a long one is not folded.
export function draw(now, still = false) {
  if (!box) return;
  if (now?.id !== part?.id) whole = still;
  part = now && { ...now };
  small = new Map();
  for (const c of project().cuts) {
    if (c.kind !== "um" || !["accepted", "auto"].includes(stateOf(c))) continue;
    const near = all.slice(since(c.was.cut_out - 5), since(c.was.cut_in + 2));
    for (const word of goes(c, near)) small.set(word, c.id);
  }
  strike();
  handles();
  place();
}

// Shows an edge of the part somewhere else while it is dragged.
export function shift(edges) {
  Object.assign(part, edges);
  strike();
}

function strike() {
  const parts = project()
    .parts.map((p) => (p.id === part?.id ? part : p))
    .filter((p) => p.choice !== "keep")
    .sort((a, b) => isOut(b) - isOut(a));
  all.forEach((word, i) => {
    const t = middle(word);
    const of = parts.find((p) => t > p.cut_out && t < p.cut_in);
    const mark = of ? (isOut(of) ? "gone" : "maybe") : small.has(word) ? "small" : "";
    if (mark === marks[i]) return;
    if (marks[i]) nodes[i].classList.remove(marks[i]);
    if (mark) nodes[i].classList.add(mark);
    marks[i] = mark;
  });
}

// The edges of the part on screen, and the words in the middle of a long one folded away.
function handles() {
  box.querySelectorAll(".edge,.folded").forEach((n) => n.remove());
  box.querySelectorAll(".word[hidden],.lanes[hidden],p[hidden]").forEach((n) => (n.hidden = false));
  fold = null;
  if (!part) return;
  const going = [];
  for (let i = since(part.cut_out - 15); i < all.length && all[i][2] < part.cut_in; i++) {
    const t = middle(all[i]);
    if (t > part.cut_out && t < part.cut_in) going.push(i);
  }
  if (!going.length) return;
  const edge = (name) => el("span", { class: "edge", "data-edge": name, title: "Drag to move this edge" });
  nodes[going[0]].before(edge("cut_out"));
  // Words of several people may end the part together. The last to start is not always the last line.
  nodes[going.at(-1)].after(edge("cut_in"));
  if (whole || going.length <= WORDS) return;
  const inner = going.slice(ENDS, -ENDS);
  fold = [inner[0], inner.at(-1)];
  const long = all[fold[1]][3] - all[fold[0]][2];
  const text = long < 60 ? `${long.toFixed(0)} s` : `${Math.floor(long / 60)} min ${Math.floor(long % 60)} s`;
  nodes[inner[0]].before(button(`... ${text} more`, unfold, { class: "link folded" }), " ");
  for (const i of inner) nodes[i].hidden = true;
  for (const line of new Set(inner.flatMap((i) => [nodes[i].closest(".lanes"), nodes[i].closest("p")])))
    if (line) line.hidden = !line.querySelector(".word:not([hidden]),.folded");
}

function unfold() {
  whole = true;
  handles();
}

const scroll = (to) => {
  box.scrollTop = to;
  scrolled = box.scrollTop;
};

// Whether it follows what is said, or stays where the person went.
export const hold = (on) => (still = on);

// ---- in step with the tracks

// Shades the words that the tracks show from `from` to `to`. With `follow` they come into view if
// none of them is.
export function stretch(from, to, follow) {
  if (!box || !nodes.length) return;
  const now = [since(from), since(to)];
  for (let i = seen[0]; i < seen[1]; i++) if (i < now[0] || i >= now[1]) nodes[i]?.classList.remove("seen");
  for (let i = now[0]; i < now[1]; i++) nodes[i].classList.add("seen");
  seen = now;
  if (!follow) return;
  const near = Math.min(now[0], nodes.length - 1);
  const [a, b] = [spot(nodes[near]), spot(nodes[Math.max(near, now[1] - 1)])];
  if (a.top < box.scrollTop || b.top + b.height > box.scrollTop + box.clientHeight) scroll(Math.min(a.top - box.clientHeight * 0.2, a.top));
}

// The moment that is read at the top third if none of the shaded words is in view, or else null.
export function elsewhere() {
  if (!box || !nodes.length) return null;
  const inside = (i) => {
    const { top, height } = spot(nodes[i]);
    return top + height > box.scrollTop && top < box.scrollTop + box.clientHeight;
  };
  for (let i = seen[0]; i < seen[1]; i++) if (!nodes[i].hidden && inside(i)) return null;
  const area = box.getBoundingClientRect();
  const i = wordAt(area.left + 60, area.top + area.height / 3);
  return i === null ? null : all[i][2];
}

// What is said between two moments, for the tracks.
export function during(from, to) {
  const some = [];
  for (let i = since(from - 5); i < all.length && all[i][2] < to; i++) {
    const [track, text, a, b] = all[i];
    if (b > from) some.push({ track, text, from: a, to: b, mark: plain.has(i) ? "" : marks[i], now: lit.has(i) });
  }
  return some;
}

// While cuts play as recorded, what they take is not struck out.
export function recorded(cuts) {
  if (!box) return;
  for (const i of plain) nodes[i].classList.remove("plain");
  plain = new Set();
  for (const { cut_out, cut_in } of cuts)
    for (let i = since(cut_out - 5); i < all.length && all[i][2] < cut_in; i++) if (middle(all[i]) > cut_out && all[i][3] > cut_out) plain.add(i);
  for (const i of plain) nodes[i].classList.add("plain");
}

// The word at a moment on one track lights up.
export function shine(at) {
  shining?.classList.remove("lit");
  shining = null;
  if (!at || !box) return;
  for (let i = since(at.t - 5); i < all.length && all[i][2] <= at.t; i++) {
    if (all[i][0] === at.track && all[i][3] > at.t) shining = nodes[i];
  }
  shining?.classList.add("lit");
}

// Selects what is said between two moments.
export function choose(from, to) {
  if (!all.length) return;
  const [a, b] = [Math.min(from, to), Math.max(from, to)];
  const first = all.findIndex((word) => middle(word) > a);
  const last = all.findLastIndex((word) => middle(word) < b);
  if (first < 0 || last < first) return void put(Math.min(since(from), all.length - 1), 1);
  if (to >= from) select(first, last + 1, -1);
  else select(last + 1, first, 1);
}

// Offers what a right click does for what is said at `t`.
export function ask(t, x, y) {
  if (!all.length) return;
  const now = selection();
  if (!now || t < now.from || t > now.to) visit(t);
  offer(x, y);
}

// Where something is in the document, however far that is scrolled.
function spot(node) {
  const [r, area] = [node.getBoundingClientRect(), box.getBoundingClientRect()];
  return { left: r.left - area.left, top: r.top - area.top + box.scrollTop, width: r.width, height: r.height };
}

// Brings the part on screen into view.
export function show() {
  const first = box?.querySelector(".edge");
  if (first) scroll(spot(first).top - box.clientHeight / 3);
}

// Brings what is said at `t` into view, with the cursor there.
export function visit(t) {
  if (!box || !nodes.length) return;
  put(Math.min(since(t), all.length - 1), 1);
  reveal(nodes[sel.focus]);
}

function reveal(node, share = 1 / 3) {
  const { top, height } = spot(node);
  const away = top - box.scrollTop;
  if (away < 0 || away + height * 1.5 > box.clientHeight) scroll(top - box.clientHeight * share);
}

// Lights up what is said at `t`, or nothing.
export function now(t) {
  if (!box) return;
  const said = new Set();
  if (t !== null) {
    for (let i = since(t + 0.001) - 1; i >= 0 && all[i][2] > t - 15; i--) if (all[i][3] > t) said.add(i);
    if (fold && [...said].some((i) => i >= fold[0] && i <= fold[1])) unfold();
  }
  for (const i of lit) if (!said.has(i)) nodes[i].classList.remove("now");
  for (const i of said) {
    if (lit.has(i)) continue;
    if (!still) reveal(nodes[i], 0.1);
    nodes[i].classList.add("now");
  }
  lit = said;
}

// ---- what is selected

const isGone = (i) => marks[i] === "gone" || marks[i] === "small";
const range = () => (sel && sel.anchor !== sel.focus ? [Math.min(sel.anchor, sel.focus), Math.max(sel.anchor, sel.focus) - 1] : null);
// The word the cursor is at.
const beside = () => (sel ? Math.max(0, Math.min(all.length - 1, sel.side < 0 ? sel.focus - 1 : sel.focus)) : null);

// The places of all words from one to another. A cut takes that time from everyone, so what others
// say meanwhile is selected with it.
const span = (first, last) => [Math.min(all[first][2], all[last][2]), Math.max(all[first][3], all[last][3])];
function between(first, last) {
  const [from, to] = span(first, last);
  const some = [];
  for (let i = since(from - 15); i < all.length && all[i][2] < to; i++) {
    const t = middle(all[i]);
    if (i === first || i === last || (t > from && t < to)) some.push(i);
  }
  return some;
}
const chosen = () => (range() ? between(...range()) : []);

// From when to when some words are, how many, whether some of them stay or go as it is now, the
// small cuts they are in, who says them, and what is said.
function about(first, last) {
  const places = between(first, last);
  const has = (...wanted) => places.some((i) => wanted.includes(marks[i]));
  const [from, to] = span(first, last);
  return {
    from,
    to,
    count: places.length,
    stays: has("", "maybe", "small"),
    goes: has("gone", "maybe", "small"),
    cuts: [...new Set(places.map((i) => small.get(all[i])).filter((id) => id !== undefined))],
    text: places.map((i) => all[i][1]).join(" "),
  };
}

// What is selected, or nothing if there is only the cursor.
export const selection = () => (range() ? about(...range()) : null);
// The word that the cursor is at, in the same way.
export const word = () => (sel && all.length ? about(beside(), beside()) : null);
// The moment that the cursor is at.
export const cursor = () => (sel && all.length ? all[beside()][sel.side < 0 ? 3 : 2] : null);

function select(anchor, focus, side = 1) {
  const before = chosen();
  sel = { anchor, focus, side: focus === 0 ? 1 : focus >= all.length ? -1 : side };
  const after = new Set(chosen());
  for (const i of before) if (!after.has(i)) nodes[i].classList.remove("sel");
  for (const i of after) nodes[i].classList.add("sel");
  place();
}
const put = (at, side) => select(at, at, side);

// Puts the cursor at what is said at `t`, without anyone having asked for it.
export function follow(t) {
  if (!box || !all.length || range()) return;
  let i = since(t + 0.001) - 1;
  if (i < 0 || all[i][3] < t) i++;
  put(Math.min(i, all.length - 1), 1);
}

// Shows the cursor where it is.
export function place() {
  if (!box) return;
  const node = sel && nodes[beside()];
  caret.hidden = !node || node.hidden || Boolean(range());
  if (caret.hidden) return;
  const { left, top, width, height } = spot(node);
  caret.style.left = `${left + (sel.side < 0 ? width : 0) - 1}px`;
  caret.style.top = `${top}px`;
  caret.style.height = `${height}px`;
  // It is seen right where it went, and blinks after that.
  caret.style.animation = "none";
  caret.offsetWidth;
  caret.style.animation = "";
}

// The person moved the cursor, or selected something else.
function moved(...to) {
  select(...to);
  act.moved();
}

// Cuts the word before the cursor or the one after it. The cursor goes past it, so that doing it
// again takes the next one.
function erase(by) {
  let i = by < 0 ? sel.focus - 1 : sel.focus;
  while (nodes[i] && (isGone(i) || nodes[i].hidden)) i += by;
  if (!nodes[i]) return;
  const now = about(i, i);
  if (by < 0) put(i, 1);
  else put(i + 1, -1);
  reveal(nodes[i]);
  act.cut("cut", now);
}

// Once what was selected is cut, the cursor is where it began.
export function collapse() {
  if (range()) put(range()[0], 1);
}

// ---- what a right click offers

function offer(x, y) {
  const all = act.menu();
  const items = all.map((one) =>
    one
      ? button([one.text], () => {
          hide();
          one.does();
        }, { role: "menuitem", disabled: Boolean(one.off) })
      : el("hr", {}),
  );
  all.forEach((one, i) => one?.hint && items[i].append(el("small", {}, one.hint)));
  menu.replaceChildren(...items);
  menu.hidden = false;
  menu.style.left = `${Math.max(4, Math.min(x, innerWidth - menu.offsetWidth - 4))}px`;
  menu.style.top = `${Math.max(4, y + menu.offsetHeight > innerHeight - 4 ? y - menu.offsetHeight : y)}px`;
  menu.querySelector("button:enabled")?.focus({ focusVisible: false });
}
function hide() {
  if (!menu || menu.hidden) return false;
  menu.hidden = true;
  box?.focus({ preventScroll: true });
  return true;
}
addEventListener("pointerdown", (e) => menu && !menu.contains(e.target) && hide(), true);
addEventListener("blur", hide);
addEventListener("resize", () => {
  hide();
  place();
});
addEventListener(
  "keydown",
  (e) => {
    if (!menu || menu.hidden) return;
    const items = [...menu.querySelectorAll("button:enabled")];
    const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (by) items.at((items.indexOf(document.activeElement) + by) % items.length)?.focus();
    else if (e.key === "Escape" || e.key === "Tab") hide();
    else if (e.key !== "Enter" && e.key !== " ") return void hide();
    if (by || e.key === "Escape" || e.key === "Tab") e.preventDefault();
    e.stopPropagation();
  },
  true,
);

// ---- the mouse

// The word at a place on the screen, or the nearest one on its line.
function wordAt(x, y) {
  const area = box.getBoundingClientRect();
  const inside = (v, a, b) => Math.max(a + 2, Math.min(b - 2, v));
  const at = document.elementFromPoint(inside(x, area.left, area.right), inside(y, area.top, area.bottom));
  const node = at?.closest("#words .word");
  if (node) return +node.dataset.i;
  let best = null;
  for (const word of at?.closest("#words p")?.querySelectorAll(".word:not([hidden])") || []) {
    const r = word.getBoundingClientRect();
    const away = Math.max(r.top - y, y - r.bottom, 0) * 50 + Math.max(r.left - x, x - r.right, 0);
    if (!best || away < best.away) best = { away, i: +word.dataset.i };
  }
  return best?.i ?? null;
}

// Which side of a word is closer: 1 for its start and -1 for its end.
function sideOf(i, x) {
  const r = nodes[i].getBoundingClientRect();
  return x > (r.left + r.right) / 2 ? -1 : 1;
}

function listen() {
  let edge = null; // the edge that is dragged, and the word it is at
  let word = null;
  let first = null; // the word that a selection was started at
  let mouse = null; // where it is while words are selected
  let timer = null;
  let taps = { n: 0, at: 0, x: 0, y: 0 }; // clicks right after each other in one place
  const follow = () => {
    const i = wordAt(mouse.x, mouse.y);
    if (i === null || (i === first && !range())) return;
    if (i >= first) select(first, i + 1, -1);
    else select(first + 1, i, 1);
  };
  const end = () => {
    clearInterval(timer);
    if (mouse) act.moved();
    mouse = null;
  };
  box.addEventListener("pointerdown", (e) => {
    if (e.button || e.target.closest(".folded,.ear")) return;
    // The scroll bar is not a place in the text.
    if (e.target === box && e.offsetX > box.clientWidth) return;
    edge = e.target.closest(".edge")?.dataset.edge ?? null;
    word = null;
    const i = edge ? null : wordAt(e.clientX, e.clientY);
    if (!edge && i === null) return;
    e.preventDefault();
    box.focus({ preventScroll: true, focusVisible: false });
    box.setPointerCapture(e.pointerId);
    if (edge) return;
    mouse = { x: e.clientX, y: e.clientY };
    first = i;
    const more = e.timeStamp - taps.at < 450 && Math.hypot(e.clientX - taps.x, e.clientY - taps.y) < 6;
    taps = { n: more ? taps.n + 1 : 1, at: e.timeStamp, x: e.clientX, y: e.clientY };
    const line = taps.n > 2 && [...nodes[i].closest("p").querySelectorAll(".word")].map((n) => +n.dataset.i);
    if (line) select(Math.min(...line), Math.max(...line) + 1, -1);
    else if (taps.n === 2) select(i, i + 1, -1);
    else if (e.shiftKey && sel) select(sel.anchor, i >= sel.anchor ? i + 1 : i, i >= sel.anchor ? -1 : 1);
    else {
      const side = sideOf(i, e.clientX);
      put(side < 0 ? i + 1 : i, side);
    }
    if (e.shiftKey) first = sel.anchor;
    // Past the top or the bottom, the rest comes into view.
    timer = setInterval(() => {
      const area = box.getBoundingClientRect();
      const past = Math.min(0, mouse.y - area.top) + Math.max(0, mouse.y - area.bottom);
      if (!past) return;
      scroll(box.scrollTop + past / 2);
      follow();
    }, 30);
  });
  box.addEventListener("pointermove", (e) => {
    if (mouse) {
      if (Math.abs(e.clientX - mouse.x) + Math.abs(e.clientY - mouse.y) < 1) return;
      mouse = { x: e.clientX, y: e.clientY };
      return follow();
    }
    const i = edge && wordAt(e.clientX, e.clientY);
    if (i === null) return;
    const [, , from, to] = all[i];
    if (edge === "cut_out" ? from >= part.cut_in - 0.2 : to <= part.cut_out + 0.2) return;
    word = [from, to];
    act.shift(edge, edge === "cut_out" ? from : to);
  });
  box.addEventListener("pointerup", () => {
    const was = edge;
    edge = null;
    end();
    if (was && word) act.drop(was, ...word);
  });
  box.addEventListener("pointercancel", () => {
    if (edge) act.back();
    edge = null;
    end();
  });
  box.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    if (!all.length) return;
    // The key for it means the cursor, and the mouse what it is over.
    if (e.pointerType === "mouse" || e.button === 2) {
      const i = wordAt(e.clientX, e.clientY);
      if (i === null) return;
      if (!chosen().includes(i)) {
        const side = sideOf(i, e.clientX);
        moved(side < 0 ? i + 1 : i, side < 0 ? i + 1 : i, side);
      }
      return offer(e.clientX, e.clientY);
    }
    if (!sel) put(0, 1);
    const r = nodes[beside()].getBoundingClientRect();
    offer(r.left, r.bottom + 2);
  });
  // Scrolled by hand, the tracks show what is read then.
  box.addEventListener("scroll", () => {
    if (!box || Math.abs(box.scrollTop - scrolled) < 2) return;
    scrolled = box.scrollTop;
    act.scrolled();
  });
  // What the mouse is over is shown on the tracks.
  box.addEventListener("pointerover", (e) => {
    const i = !mouse && !edge ? e.target.closest(".word")?.dataset.i : undefined;
    act.point(i === undefined ? null : { track: all[i][0], from: all[i][2], to: all[i][3] });
  });
  box.addEventListener("pointerleave", () => act.point(null));
}

// ---- the keys

// The word straight above or below another one, or the same if there is none.
function level(i, by) {
  const at = spot(nodes[i]);
  const x = at.left + at.width / 2;
  let best = i;
  let line = Infinity; // how far away the line is that `best` is on
  let away = Infinity;
  // Lines that belong together are not in the order of their words, so some more are looked at.
  for (let j = i - 150; j < i + 150; j++) {
    if (!nodes[j] || nodes[j].hidden) continue;
    const node = spot(nodes[j]);
    const down = (node.top - at.top) * by;
    if (down < 4 || down > line + 4) continue;
    const far = Math.abs(node.left + node.width / 2 - x);
    if (down < line - 4 || far < away) [best, away, line] = [j, far, Math.min(line, down)];
  }
  return best;
}

// Where a key takes the cursor: a place, and which side of it.
function step(name, ctrl) {
  const now = beside();
  if (ctrl && name === "home") return [0, 1];
  if (ctrl && name === "end") return [all.length, -1];
  if (name === "home" || name === "end") {
    const { top } = spot(nodes[now]);
    const line = nodes.map((n, i) => i).slice(Math.max(0, now - 60), now + 60).filter((i) => !nodes[i].hidden && Math.abs(spot(nodes[i]).top - top) < 4);
    return name === "home" ? [Math.min(...line), 1] : [Math.max(...line) + 1, -1];
  }
  if (name === "arrowup" || name === "arrowdown") {
    const to = level(now, name === "arrowup" ? -1 : 1);
    return sel.side < 0 ? [to + 1, -1] : [to, 1];
  }
  let to = name === "arrowleft" ? sel.focus - 1 : sel.focus;
  while (nodes[to]?.hidden) to += name === "arrowleft" ? -1 : 1;
  if (!nodes[to]) return [sel.focus, sel.side];
  return name === "arrowleft" ? [to, 1] : [to + 1, -1];
}

// Does what a key means in the text. False if it means nothing there.
export function press(e) {
  if (!box || !nodes.length || e.altKey || document.querySelector("dialog[open]")) return false;
  if (e.target.matches("input,select,summary")) return false;
  const name = e.key.toLowerCase();
  const ctrl = e.ctrlKey || e.metaKey;
  if (!sel) put(0, 1);
  if (/^(arrow(left|right|up|down)|home|end)$/.test(name)) {
    // Without Shift, a selection ends at the side that the key points to.
    const edge = !e.shiftKey && range() && { arrowleft: [range()[0], 1], arrowright: [range()[1] + 1, -1] }[name];
    const [to, side] = edge || step(name, ctrl);
    moved(e.shiftKey ? sel.anchor : to, to, side);
    reveal(nodes[beside()]);
  } else if (ctrl && name === "a") moved(0, all.length, -1);
  else if (ctrl && name === "c" && range()) navigator.clipboard?.writeText(selection().text).catch(() => {});
  else if (name === "delete" || name === "backspace" || (ctrl && name === "x" && range())) {
    // Held down, it goes on from word to word once each is cut.
    if (range()) act.cut("cut", selection());
    else erase(name === "backspace" ? -1 : 1);
  } else if (name === "escape" && range()) moved(sel.focus, sel.focus, sel.side);
  else return false;
  e.preventDefault();
  return true;
}
