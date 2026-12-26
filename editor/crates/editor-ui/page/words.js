// The transcript as a document: words are selected as in any text editor, and what goes is struck
// out where it was said (L7).
import { button, el, state } from "/app.js";
import { clock } from "/draw.js";
import { name, paragraphs, set } from "/lines.js";
import { goes } from "/pass.js";
import { stateOf } from "/scores.js";

const WORDS = 120; // a part with more words than this is folded, down to the ones at either end
const ENDS = 45;

let box = null; // the document while it is on the page
let pop = null; // what can be done with the words that are selected
let act = {}; // what the tab does: {cut, keep, play, shift, drop, back, quiet, chosen}
let all = []; // every word: [track, text, start, end], in the order they start
let nodes = []; // and what shows it
let marks = []; // what becomes of each: "", "gone", "maybe" or "small"
let small = new Map(); // the small cut that a word goes with
let lit = new Set(); // the words that are being said
let sel = null; // what is selected, as places in `all`: {anchor, focus}
let part = null; // the part on screen, with its edges as they are shown
let fold = null; // the words of it that are folded, as first and last place
let whole = false; // whether they were asked for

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
  [all, nodes, marks, lit, sel, part, fold, whole] = [[], [], [], new Set(), null, null, null, false];
  pop = el("div", { id: "pop", role: "toolbar", "aria-label": "The selected words", hidden: true });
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
  const lines = paragraphs(all).map((turn) =>
    el("p", {}, el("span", { class: "soft" }, clock(turn.start)), " ", name(turn.track), " ", ...set(all, turn, (i) => nodes[i])),
  );
  if (!lines.length) lines.push(el("p", { class: "soft" }, "Nothing is said in this episode."));
  box.replaceChildren(...lines, pop);
}

// Shows what goes and what may go, as the project is now. `now` is the part on screen.
export function draw(now) {
  if (!box) return;
  if (now?.id !== part?.id) whole = false;
  part = now && { ...now };
  small = new Map();
  for (const c of project().cuts) {
    if (c.kind !== "um" || !["accepted", "auto"].includes(stateOf(c))) continue;
    const near = all.slice(since(c.was.cut_out - 5), since(c.was.cut_in + 2));
    for (const word of goes(c, near)) small.set(word, c.id);
  }
  strike();
  handles();
  offer();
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
  const edge = (name) => el("span", { class: "edge", "data-edge": name, title: "Drag this through the words" });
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

// Brings the part on screen into view.
export function show() {
  const first = box?.querySelector(".edge");
  if (first) box.scrollTop = first.offsetTop - box.clientHeight / 3;
}

function reveal(node) {
  const top = node.offsetTop - box.scrollTop;
  if (top < 0 || top + node.offsetHeight * 2 > box.clientHeight) box.scrollTop = node.offsetTop - box.clientHeight / 3;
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
    reveal(nodes[i]);
    nodes[i].classList.add("now");
  }
  lit = said;
}

// ---- what is selected

// From when to when the words are that were picked, and the places of all words in between. A cut
// takes that time from everyone, so what others say meanwhile is selected with it.
const span = () => {
  const [a, b] = [all[sel.anchor], all[sel.focus]];
  return [Math.min(a[2], b[2]), Math.max(a[3], b[3])];
};
function chosen() {
  if (!sel) return [];
  const [from, to] = span();
  const some = [];
  for (let i = since(from - 15); i < all.length && all[i][2] < to; i++) {
    const t = middle(all[i]);
    if (i === sel.anchor || i === sel.focus || (t > from && t < to)) some.push(i);
  }
  return some;
}

// What is selected: from when to when, how many words, whether some of them stay or go as it is
// now, and the small cuts they are in.
export function selection() {
  if (!sel) return null;
  const places = chosen();
  const has = (...wanted) => places.some((i) => wanted.includes(marks[i]));
  const [from, to] = span();
  return {
    from,
    to,
    count: places.length,
    stays: has("", "maybe", "small"),
    goes: has("gone", "maybe", "small"),
    cuts: [...new Set(places.map((i) => small.get(all[i])).filter((id) => id !== undefined))],
  };
}

export function select(anchor, focus) {
  const before = chosen();
  sel = anchor === null ? null : { anchor, focus };
  const after = new Set(chosen());
  for (const i of before) if (!after.has(i)) nodes[i].classList.remove("sel");
  for (const i of after) nodes[i].classList.add("sel");
  offer();
  act.chosen();
}
export const clear = () => sel && select(null);

// What can be done with them, right below them.
let dragging = false;
function offer() {
  if (!box) return;
  pop.hidden = !sel || dragging;
  if (pop.hidden) return;
  const now = selection();
  const tool = (text, hint, does, more) => {
    const node = button(text, does, { class: "b small", ...more });
    node.append(" ", el("small", {}, hint));
    return node;
  };
  pop.replaceChildren(
    ...(now.stays ? [tool("Cut", "Delete", () => act.cut("cut"), { class: "b small go" })] : []),
    ...(now.goes ? [tool(marks[chosen()[0]] === "maybe" ? "Keep" : "Put back", "R", act.keep)] : []),
    tool(now.count > 1 ? "Play these" : "Play from here", "Space", act.play),
  );
  const places = chosen().filter((i) => !nodes[i].hidden);
  const height = (i) => nodes[i].offsetTop;
  const first = nodes[places.reduce((a, b) => (height(b) < height(a) ? b : a), places[0])];
  const last = nodes[places.reduce((a, b) => (height(b) >= height(a) ? b : a), places[0])];
  const below = last.offsetTop + last.offsetHeight + 4;
  const fits = below + pop.offsetHeight < box.scrollTop + box.clientHeight || first.offsetTop < pop.offsetHeight + 4;
  pop.style.top = `${fits ? below : Math.max(first.offsetTop, box.scrollTop + pop.offsetHeight + 4) - pop.offsetHeight - 4}px`;
  const left = (fits ? last : first).offsetLeft;
  pop.style.left = `${Math.max(4, Math.min(left, box.clientWidth - pop.offsetWidth - 8))}px`;
}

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

function listen() {
  let edge = null; // the edge that is dragged, and the word it is at
  let word = null;
  let mouse = null; // where it is while words are selected
  let timer = null;
  const follow = () => {
    const i = wordAt(mouse.x, mouse.y);
    if (i !== null && i !== sel?.focus) select(sel.anchor, i);
  };
  const end = () => {
    clearInterval(timer);
    mouse = null;
    dragging = false;
  };
  box.addEventListener("pointerdown", (e) => {
    if (e.button || e.target.closest("#pop,.folded")) return;
    // The scroll bar is not a place in the text.
    if (e.target === box && e.offsetX > box.clientWidth) return;
    edge = e.target.closest(".edge")?.dataset.edge ?? null;
    word = null;
    const i = edge ? null : wordAt(e.clientX, e.clientY);
    act.quiet();
    if (!edge && i === null) return clear();
    e.preventDefault();
    // The keys that do not mean anything for words stay with the part.
    document.activeElement?.blur();
    box.setPointerCapture(e.pointerId);
    if (edge) return clear();
    dragging = true;
    mouse = { x: e.clientX, y: e.clientY };
    select(e.shiftKey && sel ? sel.anchor : i, i);
    // Past the top or the bottom, the rest comes into view.
    timer = setInterval(() => {
      const area = box.getBoundingClientRect();
      const past = Math.min(0, mouse.y - area.top) + Math.max(0, mouse.y - area.bottom);
      if (!past) return;
      box.scrollTop += past / 2;
      follow();
    }, 30);
  });
  box.addEventListener("pointermove", (e) => {
    if (mouse) {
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
    if (mouse) {
      end();
      offer();
    }
    if (was && word) act.drop(was, ...word);
  });
  box.addEventListener("pointercancel", () => {
    if (edge) act.back();
    edge = null;
    end();
    offer();
  });
}

// ---- the keys

// The word straight above or below another one, or the same if there is none.
function beside(i, by) {
  const at = nodes[i];
  const x = at.offsetLeft + at.offsetWidth / 2;
  let best = i;
  let line = Infinity; // how far away the line is that `best` is on
  let away = Infinity;
  // Lines that belong together are not in the order of their words, so some more are looked at.
  for (let j = i - 150; j < i + 150; j++) {
    const node = nodes[j];
    const down = node && !node.hidden ? (node.offsetTop - at.offsetTop) * by : 0;
    if (down < 4 || down > line + 4) continue;
    const far = Math.abs(node.offsetLeft + node.offsetWidth / 2 - x);
    if (down < line - 4 || far < away) [best, away, line] = [j, far, Math.min(line, down)];
  }
  return best;
}

function step(i, name) {
  if (name === "arrowup") return beside(i, -1);
  if (name === "arrowdown") return beside(i, 1);
  const by = name === "arrowleft" ? -1 : 1;
  let to = i + by;
  while (nodes[to]?.hidden) to += by;
  return nodes[to] ? to : i;
}

// Does what a key means in the text. False if it means nothing there.
export function press(e) {
  if (!box || !nodes.length || e.altKey || document.querySelector("dialog[open]")) return false;
  if (e.target.matches("input,select,summary")) return false;
  const name = e.key.toLowerCase();
  if (e.target.matches("button") && (name === "enter" || name === " ") && !e.target.closest("#bar")) return false;
  const arrow = /^arrow(left|right|up|down)$/.test(name);
  const ctrl = e.ctrlKey || e.metaKey;
  if (!sel) {
    if (!arrow || ctrl || e.target !== box) return false;
    const first = part ? since(part.cut_out) : 0;
    select(Math.min(first, all.length - 1), Math.min(first, all.length - 1));
  } else if (arrow && !ctrl) {
    const to = step(sel.focus, name);
    act.quiet();
    select(e.shiftKey ? sel.anchor : to, to);
    reveal(nodes[to]);
    offer();
  } else {
    const does = {
      delete: () => act.cut("cut"),
      backspace: () => act.cut("cut"),
      enter: () => act.cut("cut"),
      o: () => act.cut("outtake"),
      r: act.keep,
      " ": act.play,
      escape: () => {
        act.quiet();
        clear();
      },
    };
    const run = ctrl ? name === "x" && does.delete : does[name];
    if (!run) return false;
    if (!e.repeat) run();
  }
  e.preventDefault();
  return true;
}
