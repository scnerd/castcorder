// Longer parts that may not belong in the episode, one at a time: heard as recorded and with it
// gone, and read as what is said around it (L1 to L6).
import { ask, attempt, button, change, el, show, state } from "/app.js";
import { clock, drawPart } from "/draw.js";
import * as editor from "/editor.js";
import { key, once, tracks, update } from "/editor.js";
import { stateOf } from "/scores.js";

const CHUNK = 40; // seconds of sound asked for at a time
const BESIDE = 25; // seconds of words shown on either side of a part
const LONG = 25; // a part longer than this is played as its start and its end
const START = 10; // seconds of each
const END = 6;
const WORDS = 120; // more words than this are folded, down to the ones at either end
const ENDS = 45;

let root = null; // the tab's part of the page while it is open
let foot = null; // and what stays at the bottom of the window
let at = null; // the id of the part on screen, or null once all are answered
let spot = 0; // where in the episode the last one was
let view = null; // the picture of its tracks: {key, from, to, peaks, cut_out, cut_in}
let said = []; // the words around it: [track, text, start, end]
let hidden = null; // when the words that are folded are said: [from, to]
let whole = false; // whether nothing is folded
let picked = null; // the word that was clicked: {from, to}
let context = null;
let source = null;
let turn = 0; // counts plays, so an old one cannot go on
let playing = null; // what is played: "before", "after" or "words"

const $ = (id) => root?.querySelector(`#${id}`) || foot?.querySelector(`#${id}`);
const project = () => state.project;
const parts = () => project().parts;
const cur = () => parts().find((p) => p.id === at);
const opened = () => parts().filter((p) => p.choice === "open");

// ---- sound

export function quiet() {
  turn++;
  source?.stop();
  source = null;
  playing = null;
  root?.querySelectorAll(".now").forEach((w) => w.classList.remove("now"));
  lights();
  picture();
}

function lights() {
  if (!root) return;
  for (const which of ["before", "after"]) $(which).setAttribute("aria-pressed", String(playing === which));
  $("again").firstChild.textContent = playing ? "Stop" : "Play";
}

function begin(which) {
  quiet();
  playing = which;
  lights();
  return turn;
}

// Shows where the sound is, at `t` in the recording.
function moment(t) {
  if (hidden && t > hidden[0] && t < hidden[1]) {
    whole = true;
    words();
  }
  const box = $("words");
  for (const word of box.querySelectorAll(".word")) {
    const now = +word.dataset.from <= t && +word.dataset.to > t;
    if (now && !word.classList.contains("now")) reveal(word);
    word.classList.toggle("now", now);
  }
  picture(t);
  editor.at(t);
  const part = cur();
  // Half a minute of a long one is enough to know what it is.
  if (playing !== "after" && !part.heard && t < part.cut_in && t > Math.min(part.cut_in - 0.3, part.cut_out + 30))
    listened(part);
}

async function listened(part) {
  part.heard = true;
  $("unheard").hidden = true;
  await attempt(() => ask("heard", part.id));
}

async function mixed(from, to) {
  const all = await Promise.all(tracks().map((t) => ask("audio", { track: t.index, from, to })));
  const sound = all.map((a) => new Float32Array(a));
  const mix = new Float32Array(Math.max(1, ...sound.map((s) => s.length)));
  for (const one of sound) for (let i = 0; i < one.length; i++) mix[i] += one[i];
  return mix;
}

// Plays samples and waits for their end. False if something else was played meanwhile.
async function sound(data, mine, tick) {
  if (mine !== turn) return false;
  const rate = project().rate;
  if (context?.sampleRate !== rate) {
    context?.close();
    context = new AudioContext({ sampleRate: rate });
  }
  if (context.state === "suspended") await context.resume();
  if (mine !== turn) return false;
  const buffer = context.createBuffer(1, data.length, rate);
  buffer.copyToChannel(data, 0);
  const own = context.createBufferSource();
  own.buffer = buffer;
  own.connect(context.destination);
  source = own;
  const begun = context.currentTime;
  const timer = tick && setInterval(() => mine === turn && tick(context.currentTime - begun), 60);
  await new Promise((done) => {
    own.onended = done;
    own.start();
  });
  clearInterval(timer);
  return mine === turn;
}

// Plays the recording from `from` until `to`, a piece at a time. False if it was stopped.
async function stream(from, to, mine) {
  // The first piece is short, so it starts at once. The next one is fetched meanwhile.
  const piece = (at, long) => at < to && attempt(() => mixed(at, Math.min(at + long, to)));
  let next = piece(from, 8);
  for (let at = from, long = 8; at < to; at += long, long = CHUNK) {
    const data = await next;
    if (!data || mine !== turn) return false;
    next = piece(at + long, CHUNK);
    if (!(await sound(data, mine, (t) => moment(at + t)))) return false;
  }
  return true;
}

const beside = () => Math.max(2, state.preferences.around);
const around = (part) => [Math.max(0, part.cut_out - beside()), Math.min(project().length, part.cut_in + beside())];

// The episode across the cut, with its fade. False if it was stopped.
async function join(part, mine) {
  const rate = project().rate;
  const half = part.fade / 2;
  const [from, to] = around(part);
  const nothing = new Float32Array(0);
  const both = await attempt(() =>
    Promise.all([
      part.cut_out > 0 ? mixed(from, part.cut_out + half) : nothing,
      part.cut_in < project().length ? mixed(part.cut_in - half, to) : nothing,
    ]),
  );
  if (!both) return false;
  const [before, after] = both;
  const fade = Math.min(before.length, after.length, Math.round(part.fade * rate));
  const start = before.length - fade;
  const out = new Float32Array(Math.max(1, start + after.length));
  for (let i = 0; i < before.length; i++) {
    const q = Math.max(0, (i - start) / Math.max(1, fade));
    out[i] += before[i] * Math.cos((q * Math.PI) / 2);
  }
  for (let i = 0; i < after.length; i++) {
    const q = Math.min(1, i / Math.max(1, fade));
    out[start + i] += after[i] * (fade ? Math.sin((q * Math.PI) / 2) : 1);
  }
  const jump = (start + fade / 2) / rate;
  return sound(out, mine, (t) => moment(t < jump ? from + t : t + (part.cut_in - half - start / rate)));
}

const wait = (ms) => new Promise((done) => setTimeout(done, ms));

// As recorded and then with it gone. Of a long one, its start and its end are enough to answer by.
async function play() {
  const part = cur();
  if (!part) return;
  const mine = begin("before");
  const [from, to] = around(part);
  let pieces = [[from, to]];
  if (part.cut_in - part.cut_out > LONG) {
    const last = Math.min(part.said[1] + 0.5, part.cut_in);
    pieces = [
      [from, part.cut_out + START],
      [Math.max(part.cut_out + START, last - END), last],
      [Math.max(last, part.cut_in - 1), to],
    ];
    // Without a long silence after what is said last, the last two are one.
    if (part.cut_in - last < 2) pieces.splice(1, 2, [pieces[1][0], to]);
  }
  for (const [a, b] of pieces) {
    if (!(await stream(a, b, mine))) return;
    await wait(250);
    if (mine !== turn) return;
  }
  playing = "after";
  lights();
  if (await join(part, mine)) quiet();
}

// Plays all of it as recorded, or only the episode with it gone. Doing it again stops it.
async function only(which) {
  const part = cur();
  if (!part) return;
  if (playing === which) return quiet();
  const mine = begin(which);
  if (await (which === "before" ? stream(...around(part), mine) : join(part, mine))) quiet();
}

async function playFrom(t) {
  const mine = begin("words");
  if (await stream(Math.max(0, t), view.to, mine)) quiet();
}

// ---- the tracks

function picture(head = null) {
  if (!root || !view || !cur()) return;
  // The words get what the tracks leave.
  const room = matchMedia(editor.FIT).matches ? root.clientHeight * 0.42 : 0;
  const { choice } = cur();
  drawPart($("tracks"), { ...view, tracks: tracks(), head, room, out: choice === "cut" || choice === "outtake" });
}

// Its edges can be dragged. A click plays from there.
function pull(node) {
  let edge = null; // the one that is dragged
  let moved = false;
  const time = (e) => {
    const box = node.getBoundingClientRect();
    return view.from + ((e.clientX - box.left) / box.width) * (view.to - view.from);
  };
  const near = (e) => {
    const reach = ((view.to - view.from) / node.clientWidth) * 9;
    const [a, b] = [Math.abs(time(e) - view.cut_out), Math.abs(time(e) - view.cut_in)];
    if (Math.min(a, b) > reach) return null;
    return a < b ? "cut_out" : "cut_in";
  };
  node.addEventListener("pointerdown", (e) => {
    if (!view) return;
    edge = near(e);
    moved = false;
    if (!edge) return;
    e.preventDefault();
    quiet();
    node.setPointerCapture(e.pointerId);
  });
  node.addEventListener("pointermove", (e) => {
    if (!view) return;
    if (!edge) {
      node.style.cursor = near(e) ? "ew-resize" : "pointer";
      return;
    }
    moved = true;
    const t = Math.max(view.from, Math.min(view.to, time(e)));
    shift(edge, edge === "cut_out" ? Math.min(t, view.cut_in - 0.2) : Math.max(t, view.cut_out + 0.2));
  });
  node.addEventListener("pointerup", (e) => {
    const was = edge;
    edge = null;
    if (!view) return;
    if (!was) return void playFrom(time(e));
    if (moved) drop(was, view[was], view[was]);
  });
  node.addEventListener("pointercancel", () => {
    edge = null;
    back();
  });
}

// Shows an edge somewhere else while it is dragged.
function shift(edge, t) {
  view[edge] = t;
  strike();
  picture();
}
function back() {
  if (!cur()) return;
  Object.assign(view, { cut_out: cur().cut_out, cut_in: cur().cut_in });
  strike();
  picture();
}

// Puts an edge where what is said from `from` to `to` is the first or the last thing to go.
function drop(edge, from, to) {
  const [a, b] = cur().said;
  if (edge === "cut_out") move({ there: at }, from, Math.max(b, to, from + 0.1));
  else move({ there: at }, Math.min(a, from, to - 0.1), to);
}

// ---- the words

const middle = ([, , a, b]) => (a + b) / 2;
const goes = (t) => t > view.cut_out && t < view.cut_in;

function strike() {
  for (const word of $("words").querySelectorAll(".word"))
    word.classList.toggle("gone", goes((+word.dataset.from + +word.dataset.to) / 2));
}

function reveal(node) {
  const box = $("words");
  const top = node.offsetTop - box.scrollTop;
  if (top < 0 || top + node.offsetHeight * 2 > box.clientHeight) box.scrollTop = node.offsetTop - box.clientHeight / 3;
}

// What is said around the part, a line for each time someone starts. Words that go are struck out,
// between two edges that can be dragged.
function words() {
  const box = $("words");
  const lines = [];
  const going = said.filter((w) => goes(middle(w)));
  const fold = !whole && going.length > WORDS ? going.slice(ENDS, -ENDS) : [];
  const folded = new Set(fold);
  hidden = fold.length ? [fold[0][2], fold.at(-1)[3]] : null;
  const edge = (name) => el("span", { class: "edge", "data-edge": name, title: "Drag this through the words" });
  let line = null;
  let who = null;
  let last = 0;
  for (const word of said) {
    const [track, text, a, b] = word;
    if (word === fold[0]) {
      const open = () => {
        whole = true;
        words();
      };
      lines.push(el("p", {}, button(`... ${length(hidden[1] - hidden[0])} more`, open, { class: "link" })));
      who = null;
    }
    if (folded.has(word)) continue;
    if (track !== who || a - last > 4) {
      line = el("p", {}, el("span", { class: "soft" }, `${clock(a)} ${project().tracks[track].name}`), " ");
      lines.push(line);
      who = track;
    }
    last = b;
    const node = el("button", { type: "button", class: `word${goes(middle(word)) ? " gone" : ""}` }, text);
    Object.assign(node.dataset, { from: a, to: b });
    if (picked?.from === a && picked.to === b) node.setAttribute("aria-pressed", "true");
    if (word === going[0]) line.append(edge("cut_out"));
    line.append(node, " ");
    if (word === going.at(-1)) line.append(edge("cut_in"), " ");
  }
  if (!lines.length) lines.push(el("p", { class: "soft" }, "Nothing is said around here."));
  box.replaceChildren(...lines);
  fade();
}

const fade = () => {
  const box = $("words");
  box?.classList.toggle("more", box.scrollHeight - box.scrollTop - box.clientHeight > 24);
};

function read(box) {
  let edge = null; // the one that is dragged, and the word it is at
  let word = null;
  box.addEventListener("scroll", fade);
  box.addEventListener("click", (e) => {
    const node = e.target.closest(".word");
    if (!node) return;
    box.querySelector('[aria-pressed="true"]')?.setAttribute("aria-pressed", "false");
    node.setAttribute("aria-pressed", "true");
    picked = { from: +node.dataset.from, to: +node.dataset.to };
    tools();
    playFrom(picked.from - 0.1);
  });
  box.addEventListener("pointerdown", (e) => {
    edge = e.target.closest(".edge")?.dataset.edge ?? null;
    word = null;
    if (!edge) return;
    e.preventDefault();
    quiet();
    box.setPointerCapture(e.pointerId);
  });
  box.addEventListener("pointermove", (e) => {
    const node = edge && document.elementFromPoint(e.clientX, e.clientY)?.closest("#words .word");
    if (!node) return;
    const [from, to] = [+node.dataset.from, +node.dataset.to];
    if (edge === "cut_out" ? from >= view.cut_in - 0.2 : to <= view.cut_out + 0.2) return;
    word = [from, to];
    shift(edge, edge === "cut_out" ? from : to);
  });
  box.addEventListener("pointerup", () => {
    const was = edge;
    edge = null;
    if (was && word) drop(was, ...word);
  });
  box.addEventListener("pointercancel", () => {
    if (edge) back();
    edge = null;
  });
}

function tools() {
  $("first").disabled = $("last").disabled = !picked;
}

// ---- doing things

// What was meant for a part is dropped if another one has come up since.
function here(work) {
  const meant = at;
  return once(async () => {
    const part = cur();
    if (root && part && part.id === meant) await work(part);
  });
}

function next() {
  const open = opened();
  at = (open.find((p) => p.cut_out > cur().cut_out) || open[0])?.id ?? null;
}

const answer = (choice) =>
  here(async (part) => {
    quiet();
    if (!(await change("choose", [part.id, choice]))) return;
    next();
    update(true);
  });

function move(part, from, to) {
  quiet();
  return here(async () => {
    const ok = await change("part", { part, from, to });
    if (!ok) return back();
    await update();
    if (state.preferences.play_after_drag) only("after");
  });
}

const mark = (text) =>
  here(async (part) => {
    const marker = text === undefined ? (part.marker === null ? "" : null) : text;
    if (await change("mark_part", [part.id, marker])) update();
  });

function go(by) {
  const i = at === null ? parts().length : parts().findIndex((p) => p.id === at);
  const to = parts()[i + by];
  if (!to) return;
  at = to.id;
  update(true);
}

// On to what is left once every part is answered.
const onward = () => (project().cuts.some((c) => stateOf(c) === "open") ? editor.go("cuts", undefined, true) : editor.go("write"));

// ---- putting it on the page

const length = (s) => (s < 60 ? `${s.toFixed(0)} s` : `${Math.floor(s / 60)} min ${Math.floor(s % 60)} s`);
const WHY = {
  before: (why) => `The show seems to start with "${why}"`,
  after: (why) => `The show seems to end with "${why}"`,
  retake: (why) => `"${why}" is said again right after`,
  talk: (why) => `Someone says "${why}"`,
};
const DONE = { keep: "You kept this one.", cut: "You cut this one.", outtake: "You cut this one and saved it as an outtake." };
const sentence = (text) => text.charAt(0).toUpperCase() + text.slice(1).replace(/\.$/, "");

export async function render(autoplay) {
  if (!root) return;
  // The last one may not be suggested any more, or a new one may have come.
  if (!cur()) at = (opened().find((p) => p.cut_out >= spot) || opened()[0])?.id ?? null;
  const part = cur();
  const count = (...choices) => parts().filter((p) => choices.includes(p.choice)).length;
  const tally = parts().length ? `${count("cut", "outtake")} cut, ${count("keep")} kept, ${count("open")} to go` : "";
  $("one").hidden = !part;
  $("done").hidden = Boolean(part);
  for (const id of ["again", "mark", "rej", "out", "acc"]) $(id).disabled = !part;
  if (!part) {
    quiet();
    view = null;
    editor.where("", tally);
    editor.at(null);
    return finished();
  }
  spot = part.cut_out;
  const place = parts().indexOf(part) + 1;
  editor.where(`Part ${place} of ${parts().length}: ${part.title}, ${length(part.cut_in - part.cut_out)}`, tally);
  const why = part.quoted ? WHY[part.kind](part.why) : sentence(part.why) || "You pointed this out";
  $("why").textContent = `${why}. ${DONE[part.choice] ? `${DONE[part.choice]} Answering again changes it.` : ""}`;
  $("unheard").hidden = part.heard;
  $("mark").setAttribute("aria-pressed", String(part.marker !== null));
  $("note").hidden = part.marker === null;
  if (document.activeElement !== $("note")) $("note").value = part.marker || "";
  for (const [id, choice] of [["rej", "keep"], ["out", "outtake"], ["acc", "cut"]])
    $(id).setAttribute("aria-pressed", String(part.choice === choice));
  const now = [part.id, part.cut_out, part.cut_in].join(" ");
  if (view?.key !== now) await load(part, now);
  else if (!playing) picture();
  if (view?.key !== now || !root) return;
  if (!playing) editor.at(part.cut_out);
  if (autoplay) play();
}

let wanted = null; // the one that is loaded, so that an older one that comes in later is left
async function load(part, key) {
  quiet();
  const other = view?.id !== part.id;
  wanted = key;
  if (other) {
    whole = false;
    $("words").replaceChildren();
  }
  picked = null;
  tools();
  const [from, to] = [Math.max(0, part.cut_out - BESIDE), Math.min(project().length, part.cut_in + BESIDE)];
  const both = await attempt(() => Promise.all([ask("around", { from, to }), ask("overview", { steps: 1200, from, to })]));
  if (!both || !root || wanted !== key || at !== part.id) return;
  said = both[0].words.sort((x, y) => x[2] - y[2]);
  view = { key, id: part.id, from, to, peaks: both[1], cut_out: part.cut_out, cut_in: part.cut_in };
  words();
  picture();
  const first = $("words").querySelector(".edge");
  if (other && first) $("words").scrollTop = first.offsetTop - $("words").clientHeight / 3;
  fade();
}

// Every part has an answer, or there are none.
function finished() {
  const some = parts().length;
  const left = project().cuts.filter((c) => stateOf(c) === "open").length;
  $("done").replaceChildren(
    el("h2", {}, some ? "Every longer part is answered" : "No longer parts"),
    el(
      "p",
      { class: "soft" },
      some
        ? "You can still go back to any of them and change it, with Back or on the timeline above. One that was cut comes back whole, with the cuts inside it."
        : "Nothing was found that sounds like chatter around the show, a retake or production talk.",
    ),
    el(
      "div",
      { class: "row" },
      button(left ? "Go on to the cuts" : "Go on to write the edit", onward, { class: "b go", id: "onward" }),
      button("Look for more in the settings", () => editor.settings(true)),
    ),
  );
}

function build() {
  const small = (id, text, hint, act) => {
    const node = button(text, act, { id, class: "b small" });
    if (hint) node.append(" ", el("small", {}, hint));
    return node;
  };
  const from = (edge) => () => picked && drop(edge, picked.from, picked.to);
  return el(
    "div",
    { id: "parts" },
    el(
      "main",
      { id: "one", class: "panel" },
      el(
        "div",
        { class: "row" },
        el("p", { id: "why" }),
        el("span", { id: "unheard", class: "badge" }, "Not heard yet"),
        el("input", {
          id: "note",
          type: "text",
          hidden: true,
          placeholder: "Note on the marker (optional)",
          "aria-label": "Note on the marker",
          onchange: (e) => mark(e.target.value.trim()),
        }),
      ),
      el("canvas", {
        id: "tracks",
        role: "img",
        "aria-label": "The tracks around this part. Drag its edges, or click to play from there.",
      }),
      el(
        "div",
        { class: "row", id: "tools" },
        small("before", "All of it as recorded", "1", () => only("before")),
        small("after", "With it cut", "2", () => only("after")),
        el("span", { class: "gap" }),
        el("span", { class: "soft" }, "Click a word to hear it, or drag the red edges."),
        small("first", "Cut starts here", "", from("cut_out")),
        small("last", "Cut ends here", "", from("cut_in")),
      ),
      el("div", { id: "words", role: "group", "aria-label": "What is said" }),
    ),
    el("section", { id: "done", class: "panel", hidden: true }),
  );
}

const controls = () =>
  el(
    "div",
    { id: "bar", class: "panel three" },
    key("again", "Play", "Space", () => (playing ? quiet() : play())),
    key("prev", "Back", "Left", () => go(-1)),
    key("skip", "Next", "Right", () => go(1)),
    key("mark", "Marker", "M", () => mark(), { "aria-pressed": "false" }),
    el("span", { class: "gap" }),
    key("rej", "Keep", "R", () => answer("keep"), { class: "b no" }),
    key("out", "Cut, save as outtake", "O", () => answer("outtake")),
    key("acc", "Cut", "Enter", () => answer("cut"), { class: "b go" }),
  );

const KEYS = {
  enter: () => (at === null ? onward() : answer("cut")),
  r: () => answer("keep"),
  o: () => answer("outtake"),
  m: () => mark(),
  " ": () => (playing ? quiet() : play()),
  arrowleft: () => go(-1),
  arrowright: () => go(1),
  1: () => only("before"),
  2: () => only("after"),
};
addEventListener("keydown", (e) => root && editor.press(e, KEYS));

// ---- finding more, which goes with the settings

let finds = null;

// Where nothing was found, the person can say where the show starts or ends. Their own language
// model can read the words for more. Nothing is sent before they ask.
export function finder() {
  const pointOut = (kind, text) =>
    button(text, async () => {
      const end = project().length;
      const [from, to] = kind === "before" ? [0, Math.min(5, end / 2)] : [Math.max(end - 5, end / 2), end];
      if (!(await change("part", { part: { new: kind }, from, to }))) return;
      editor.go("parts", parts().find((p) => p.kind === kind)?.id);
    }, { class: "b small" });
  finds = { before: pointOut("before", "Say where the show starts"), after: pointOut("after", "Say where the show ends") };

  const { helper } = state.preferences;
  const inputs = {};
  const field = (name, text, type = "text") => [
    el("label", { for: `helper-${name}` }, text),
    (inputs[name] = el("input", { id: `helper-${name}`, type, value: helper[name], autocomplete: "off", spellcheck: false })),
  ];
  const look = async (e) => {
    e.preventDefault();
    quiet();
    const wanted = {};
    for (const [name, input] of Object.entries(inputs)) wanted[name] = input.value.trim();
    const kept = await attempt(() => ask("preferences", { ...state.preferences, helper: wanted }));
    if (!kept) return;
    state.preferences = kept;
    if (!(await change("ask_helper"))) return;
    forget(); // so that the first one that is not answered comes up
    show("parts");
  };
  return el(
    "div",
    { class: "finder" },
    el("div", { class: "row" }, finds.before, finds.after),
    el(
      "details",
      { class: "helper" },
      el("summary", {}, "Have a language model look for more"),
      el(
        "p",
        { class: "soft" },
        "Sends the words, not the sound, to the model you name here. It starts out as Ollama on this computer, so the words stay here. Any server with an OpenAI-style API works. Small models are often wrong, so expect to keep most of what it finds.",
      ),
      el(
        "form",
        { onsubmit: look },
        ...field("url", "Address"),
        ...field("model", "Model"),
        ...field("key", "Key, if it needs one", "password"),
        el("button", { type: "submit", class: "b small" }, "Look for more"),
      ),
    ),
  );
}

export function sync() {
  for (const [kind, node] of Object.entries(finds)) node.hidden = parts().some((p) => p.kind === kind);
}

// ---- the tab

export function start(bench, bottom) {
  root = build();
  foot = bottom;
  bench.replaceChildren(root);
  foot.replaceChildren(controls());
  pull($("tracks"));
  read($("words"));
  // A click leaves the keys to the part: Enter cuts it and does not press this again.
  root.addEventListener("click", (e) => e.detail && e.target.closest("button")?.blur());
  tools();
}

export function stop() {
  if (root) quiet();
  root = null;
  foot = null;
  view = null;
}

export const place = () => at;
export const pick = (id) => (at = id);
export function redraw() {
  // While it is played, the next moment draws it.
  if (!playing) picture();
  fade();
}
export function forget() {
  at = null;
  spot = 0;
}
