// The fast pass: hear each cut before and after, move its edges, accept or reject.
import { ask, attempt, button, change, el, say, state } from "/app.js";
import { drawAfter, drawBefore, grab, layout, readColours } from "/draw.js";
import * as editor from "/editor.js";
import { go as open, once, shows, tracks, tuner, update } from "/editor.js";
import { panel, stateOf } from "/scores.js";

let root = null; // the tab's part of the page while it is open
let foot = null; // and what stays at the bottom of the window
let at = null; // the id of the cut on screen, or null once all are answered
let scores = null; // the scores of all cuts, under the timeline
let spot = 0; // where in the episode the last one was
let drag = null; // {part, cut} while an edge is dragged
let context = null;
let playing = null; // {which, source, begun, from, map}
let turn = 0; // counts plays, so an old one cannot go on
const pieces = new Map(); // what is loaded around each cut

// Where the page is as high as the window, and never scrolls. As in app.css.
const FIT = "(min-width: 1000px) and (min-height: 600px)";
const $ = (id) => root?.querySelector(`#${id}`) || foot?.querySelector(`#${id}`);
const project = () => state.project;
const likes = () => state.preferences;
const cuts = () => project().cuts;
const cur = () => cuts().find((c) => c.id === at);
const percent = (c) => Math.round(c.score * 100);

// ---- which cut is next

function queue() {
  const open = cuts().filter((c) => stateOf(c) === "open");
  if (likes().order === "sure") open.sort((a, b) => b.score - a.score);
  if (likes().order === "unsure")
    open.sort((a, b) => Math.abs(a.score - 0.5) - Math.abs(b.score - 0.5));
  return open;
}

let walk = null; // the state whose cuts are gone through, if it is not the ones to go

function next() {
  const now = cur();
  const after = (of) => of.find((c) => now && c.cut.cut_out > now.cut.cut_out);
  const same = walk && after(cuts().filter((c) => stateOf(c) === walk));
  if (!same) walk = null;
  const open = queue();
  const later = likes().order === "episode" ? after(open) : undefined;
  at = (same || later || open[0])?.id ?? null;
}

// Goes through every cut of a state, from here on. Doing it again ends that.
export function through(state) {
  if (walk === state) {
    walk = null;
    return update();
  }
  const of = cuts().filter((c) => stateOf(c) === state);
  const to = of.find((c) => c.id !== at && c.cut.cut_out >= spot) || of[0];
  if (!to) return;
  walk = state === "open" ? null : state;
  at = to.id;
  update(true);
}

// ---- the sound around a cut

const view = (c) => {
  const beside = likes().around + 0.35;
  return [
    Math.max(0, Math.min(c.was.cut_out - beside, c.gap[0] - 0.25)),
    Math.min(project().length, Math.max(c.was.cut_in + beside, c.gap[1] + 0.25)),
  ];
};

function load(c) {
  const [from, to] = view(c);
  // While the settings change, a cut moves a little and what is loaded still covers it.
  const beside = likes().around;
  for (const [key, piece] of pieces) {
    if (!key.startsWith(`${c.id} `) || !piece.ready || piece.beside !== beside) continue;
    if (piece.from <= Math.max(0, c.cut.cut_out - beside) && piece.to >= Math.min(project().length, c.cut.cut_in + beside))
      return piece;
  }
  const key = `${c.id} ${from} ${to}`;
  if (!pieces.has(key)) {
    const piece = { from, to, beside, ready: false, audio: {}, words: [], breaths: [] };
    // Dragging can bring in a little more than is shown.
    piece.start = Math.max(0, from - 1);
    piece.loading = (async () => {
      const [around, ...sound] = await Promise.all([
        ask("around", { from, to }),
        ...tracks().map((t) => ask("audio", { track: t.index, from: piece.start, to: to + 1 })),
      ]);
      Object.assign(piece, around);
      tracks().forEach((t, i) => (piece.audio[t.index] = new Float32Array(sound[i])));
      piece.ready = true;
    })();
    piece.loading.catch(() => pieces.delete(key));
    pieces.set(key, piece);
    if (pieces.size > 8) pieces.delete(pieces.keys().next().value);
  }
  return pieces.get(key);
}

const empty = new Float32Array(1);
function take(piece, track, from, to) {
  const all = piece.audio[track];
  if (!all) return empty;
  const rate = project().rate;
  const a = Math.max(0, Math.round((from - piece.start) * rate));
  return all.subarray(a, Math.max(a, Math.round((to - piece.start) * rate)));
}

// The track as it will sound, from `from` to `to` in the time of the cut episode.
function edited(piece, cut, track, from, to) {
  const rate = project().rate;
  const half = cut.fade / 2;
  const gone = cut.cut_in - cut.cut_out;
  const out = new Float32Array(Math.max(1, Math.round((to - from) * rate)));
  const before = take(piece, track, from, cut.cut_out + half);
  const start = Math.max(0, Math.round((cut.cut_out - half - from) * rate));
  const after = take(piece, track, from + start / rate + gone, to + gone);
  const fade = Math.max(1, Math.round(cut.fade * rate));
  for (let i = 0; i < out.length; i++) {
    const q = Math.min(1, Math.max(0, (i - start + 0.5) / fade));
    let sample = 0;
    if (q < 1) sample += (before[i] || 0) * Math.cos((q * Math.PI) / 2);
    if (i >= start) sample += (after[i - start] || 0) * Math.sin((q * Math.PI) / 2);
    out[i] = sample;
  }
  return out;
}

function stopSound() {
  turn++;
  if (playing) {
    playing.source.onended = null;
    playing.source.stop();
  }
  playing = null;
}

async function play(only) {
  const c = cur();
  if (!c || !root) return;
  stopSound();
  const mine = turn;
  const piece = load(c);
  if (!piece.ready) await attempt(() => piece.loading);
  if (mine !== turn || !piece.ready || cur()?.id !== c.id) return;
  const rate = project().rate;
  context ??= new AudioContext({ sampleRate: rate });
  if (context.sampleRate !== rate) {
    context.close();
    context = new AudioContext({ sampleRate: rate });
  }
  if (context.state === "suspended") await context.resume();
  const both = likes().play_before ? ["before", "after"] : ["after"];
  for (const which of only ? [only] : both) {
    if (mine !== turn) return;
    const cut = drag?.cut || cur().cut;
    const from = Math.max(piece.from, cut.cut_out - likes().around);
    const gone = cut.cut_in - cut.cut_out;
    const to = Math.min(piece.to, cut.cut_in + likes().around) - (which === "after" ? gone : 0);
    const parts = tracks().map((t) =>
      which === "after" ? edited(piece, cut, t.index, from, to) : take(piece, t.index, from, to),
    );
    const mix = context.createBuffer(1, Math.max(...parts.map((p) => p.length), 1), rate);
    const data = mix.getChannelData(0);
    for (const part of parts) for (let i = 0; i < part.length; i++) data[i] += part[i];
    // A few milliseconds in and out, so starting and stopping makes no click of its own.
    const soft = Math.min(Math.round(rate * 0.005), data.length >> 1);
    for (let i = 0; i < soft; i++) {
      data[i] *= i / soft;
      data[data.length - 1 - i] *= i / soft;
    }
    const source = context.createBufferSource();
    source.buffer = mix;
    source.connect(context.destination);
    playing = { which, source, begun: context.currentTime, from };
    root.querySelector("#l1").classList.toggle("on", which === "before");
    root.querySelector("#l2").classList.toggle("on", which === "after");
    requestAnimationFrame(tick);
    await new Promise((done) => {
      source.onended = done;
      source.start();
    });
    if (mine !== turn) return;
    playing = null;
    lights();
    draw();
    if (which === "before" && !only) await new Promise((done) => setTimeout(done, 250));
  }
}

function lights() {
  for (const id of ["l1", "l2"]) $(id)?.classList.remove("on");
}

const head = () => (playing ? playing.from + context.currentTime - playing.begun : null);
function tick() {
  if (!playing || !root) return;
  draw();
  requestAnimationFrame(tick);
}

// ---- the settings

let wanted = null; // settings that are still to be sent, only ever the last ones
let taken = null; // the cut on screen when a slider was taken

export const tuning = () => wanted !== null;

export function tune(style) {
  stopSound();
  taken ??= JSON.stringify([at, cur()?.cut]);
  const waiting = wanted !== null;
  wanted = structuredClone(style);
  if (waiting) return;
  once(async () => {
    const was = cur();
    const style = wanted;
    wanted = null;
    await change("tune", style);
    if (!project()?.cuts) return;
    const now = cur();
    tuner.say(root && now && now.decision !== "open" ? `You ${now.decision} this cut, so it stays as it is.` : "");
    // Unless the person went elsewhere meanwhile.
    if (was && !now && at === was.id) {
      const far = (c) => Math.abs(c.cut.cut_out - was.cut.cut_out);
      at = [...cuts()].sort((a, b) => far(a) - far(b))[0]?.id ?? null;
      if (root && at !== null) tuner.say("The cut you were at is not proposed any more. This is the nearest one.");
    }
    update();
  });
}

// The slider was let go: the cut on screen is played if it changed, as after a drag.
export const rest = () =>
  once(async () => {
    const changed = taken !== JSON.stringify([at, cur()?.cut]);
    taken = null;
    if (root && changed && cur() && likes().play_after_drag) play("after");
  });

export function find(kind) {
  const of = cuts().filter((c) => (c.kind === "um") === (kind === "um"));
  const near = cur()?.cut.cut_out ?? 0;
  const to =
    of.find((c) => c.decision === "open" && c.cut.cut_out > near) ||
    of.find((c) => c.decision === "open") ||
    of[0];
  if (!to) return say(`No ${kind} is proposed with these settings.`);
  tuner.say("");
  open("cuts", to.id, true);
}

// ---- pictures

function picture() {
  const c = cur();
  const piece = load(c);
  const cut = drag?.cut || c.cut;
  const gone = Math.min(c.gap[1], cut.cut_in) - Math.max(c.gap[0], cut.cut_out);
  return {
    from: piece.from,
    to: piece.to,
    tracks: tracks(),
    about: tracks()
      .filter((t) => t.name === c.who || c.also.includes(t.name))
      .map((t) => t.index),
    tape: likes().tape,
    room: matchMedia(FIT).matches ? $("stage").clientHeight - 6 : 0,
    cut,
    gap: c.gap,
    left: c.gap[1] - c.gap[0] - Math.max(0, gone),
    breaths: piece.breaths,
    take: (...a) => take(piece, ...a),
    edited: (track, from, to) => edited(piece, cut, track, from, to),
    playing: playing?.which,
    head: head(),
  };
}

let drawing = false;
function draw() {
  if (drawing || !root || !cur()) return;
  drawing = true;
  requestAnimationFrame(() => {
    drawing = false;
    if (!root || !cur()) return;
    const v = picture();
    drawBefore($("wave"), v);
    drawAfter($("res"), v);
    editor.at(v.head ?? v.cut.cut_out);
    meters(v);
  });
}

function meters(v) {
  for (const [id, which] of [
    ["l1", "before"],
    ["l2", "after"],
  ])
    $(id)
      .querySelectorAll("i")
      .forEach((meter, i) => {
        let top = 0;
        if (v.playing === which) {
          const gone = which === "after" && v.head > v.cut.cut_out ? v.cut.cut_in - v.cut.cut_out : 0;
          const part = v.take(v.tracks[i].index, v.head + gone - 0.03, v.head + gone + 0.02);
          for (const s of part) top = Math.max(top, Math.abs(s));
        }
        meter.style.setProperty("--v", Math.min(1, Math.sqrt(top) * 1.15));
      });
}

function heads() {
  if (!cur()) return;
  const v = picture();
  for (const [id, name, main] of [
    ["l1", "Before", true],
    ["l2", "After", false],
  ]) {
    const { top, rows } = layout(main, v);
    const title = el("b", {}, name);
    title.style.height = `${top}px`;
    $(id).firstElementChild.replaceChildren(
      title,
      ...rows.map(({ h, track }) => {
        const row = el("div", {}, el("span", { title: track.name }, track.name), el("i"));
        row.style.height = `${h + 6}px`;
        row.style.setProperty("--c", `var(--t${track.colour})`);
        return row;
      }),
    );
  }
}

// ---- words

const kind = (c) => (c.kind === "um" ? "um" : "pause");
const who = (c) => [c.who, ...c.also].filter(Boolean).join(" and ");
export const title = (c) => (c.kind === "um" ? `${who(c)}, um` : "Pause");
export const done = { accepted: "accepted", rejected: "rejected", auto: "accepted automatically", open: "not answered" };

function said(c) {
  const box = $("said");
  const piece = load(c);
  if (!piece.ready) {
    box.textContent = "...";
    return;
  }
  box.replaceChildren();
  let last = null;
  let marked = false;
  const mark = () => {
    if (marked) return;
    marked = true;
    const seconds = (c.gap[1] - c.gap[0]).toFixed(1);
    box.append(el("mark", {}, `${seconds} s pause`), " ");
  };
  for (const [track, text, a, b] of piece.words) {
    const middle = (a + b) / 2;
    const inside = middle > c.was.cut_out && middle < c.was.cut_in;
    if (kind(c) === "pause" && middle > c.gap[1]) mark();
    if (track !== last) box.append(el("b", {}, `${project().tracks[track].name}: `));
    last = track;
    box.append(inside && kind(c) === "um" ? el("mark", {}, text) : text, " ");
  }
  if (kind(c) === "pause") mark();
}

function judge(c) {
  const box = $("score");
  $("check").textContent = c.takes_sound
    ? "Takes out a sound that may be a word."
    : c.unsure
      ? "The transcript is not sure this is an um."
      : "";
  if (c.auto) {
    const { line } = project().auto[c.kind];
    box.textContent = `Accepted automatically: it scores ${percent(c)} and the line is at ${Math.round(line * 100)}. Accept or reject it to decide yourself.`;
    return;
  }
  if (c.decision !== "open") {
    box.textContent = `${c.unheard ? "Answered unheard: " : "You "}${done[c.decision]}${c.unheard ? "" : " this one"}. Answering again changes it.`;
    return;
  }
  const like = cuts().filter((o) => o.decision !== "open" && !o.unheard && o.score >= c.score);
  const yes = like.filter((o) => o.decision === "accepted").length;
  box.textContent =
    `Score ${percent(c)}.` +
    (like.length
      ? ` You accepted ${yes} of the ${like.length} you heard that scored this or higher.`
      : "");
}

function numbers() {
  const { cut_out, cut_in, fade } = drag?.cut || cur().cut;
  for (const [id, value] of [
    ["nout", cut_out],
    ["nback", cut_in],
    ["nfade", fade],
  ])
    if (document.activeElement !== $(id)) $(id).value = value.toFixed(2);
  $("takes").textContent = `Takes out ${(cut_in - cut_out).toFixed(2)} s`;
}

// ---- doing things

// What was meant for a cut is dropped if another one has come up since: nobody has seen that one
// yet.
function here(work) {
  const meant = at;
  return once(async () => {
    const c = cur();
    if (c && c.id === meant) await work(c);
  });
}

const answer = (decision) =>
  here(async (c) => {
    stopSound();
    if (await change("answer", { id: c.id, decision })) {
      next();
      update(true);
    }
  });

const move = (cut, replay = true) =>
  here(async (c) => {
    const ok = await change("adjust", { id: c.id, ...cut });
    drag = null;
    update();
    if (ok && replay && likes().play_after_drag) play("after");
  });

const mark = (text) =>
  here(async (c) => {
    const marker = text === undefined ? (c.marker === null ? "" : null) : text;
    if (await change("mark", { id: c.id, marker })) update();
  });

function go(by) {
  const all = cuts().filter((c) => !walk || c.id === at || stateOf(c) === walk);
  const i = at === null ? all.length : all.findIndex((c) => c.id === at);
  const to = all[i + by];
  if (!to) return;
  at = to.id;
  update(true);
}

async function like(name, value) {
  const kept = await attempt(() => ask("preferences", { ...likes(), [name]: value }));
  if (kept) state.preferences = kept;
  if (name === "theme") {
    document.documentElement.dataset.theme = value;
    readColours();
  }
  update();
}

// ---- putting it on the page

export function render(autoplay) {
  if (!root) return;
  // The last one may have gone with a longer part, or a new one may have come.
  if (!cur()) at = nearest();
  const c = cur();
  stopSound();
  lights();
  const count = (d) => cuts().filter((x) => stateOf(x) === d).length;
  const auto = count("auto") ? `, ${count("auto")} automatically` : "";
  const tally = `${count("accepted")} accepted${auto}, ${count("rejected")} rejected, ${count("open")} to go`;
  $("work").hidden = !c;
  $("done").hidden = Boolean(c);
  for (const id of ["again", "mark", "rej", "acc"]) $(id).disabled = !c;
  scores.sync();
  if (!c) {
    editor.at(null);
    editor.where("", tally);
    finished();
    return;
  }
  spot = c.cut.cut_out;
  const place = cuts().findIndex((x) => x.id === at) + 1;
  editor.where(`Cut ${place} of ${cuts().length}: ${title(c)}`, tally);
  editor.at(c.cut.cut_out);
  $("mark").setAttribute("aria-pressed", String(c.marker !== null));
  $("note").hidden = c.marker === null;
  if (document.activeElement !== $("note")) $("note").value = c.marker || "";
  numbers();
  judge(c);
  said(c);
  heads();
  draw();
  const piece = load(c);
  if (!piece.ready)
    attempt(async () => {
      await piece.loading;
      if (cur()?.id !== c.id || !root) return;
      said(c);
      draw();
    });
  const soon = queue().find((x) => x.id !== c.id && x.cut.cut_out > c.cut.cut_out);
  if (soon) load(soon);
  if (autoplay) play();
}

// The first cut without an answer from where the person was, or null if there is none.
function nearest() {
  const open = queue();
  return (open.find((c) => c.cut.cut_out >= spot) || open[0])?.id ?? null;
}

// Every cut has an answer, or there are none.
function finished() {
  $("done").replaceChildren(
    el("h2", {}, cuts().length ? "No cuts left to go through" : "No cuts are proposed"),
    el(
      "p",
      { class: "soft" },
      cuts().length
        ? "You can still go back to any of them and change it: with Back, on the timeline above, on the scores below, or from the list when you write the edit."
        : "The settings decide what is proposed.",
    ),
  );
}

const choice = (name, text, options) =>
  el(
    "label",
    {},
    text,
    el(
      "select",
      { name, onchange: (e) => like(name, typeof likes()[name] === "number" ? +e.target.value : e.target.value) },
      ...options.map(([value, label]) =>
        el("option", { value, selected: String(likes()[name]) === String(value) }, label),
      ),
    ),
  );
const toggle = (name, text) =>
  el(
    "label",
    { class: "tick" },
    el("input", { type: "checkbox", name, checked: likes()[name], onchange: (e) => like(name, e.target.checked) }),
    text,
  );

function build() {
  const field = (id, text, part) => [
    el("label", { for: id }, text),
    el("input", {
      id,
      type: "number",
      step: 0.01,
      min: 0,
      onchange: (e) => {
        const value = e.target.valueAsNumber;
        if (Number.isFinite(value)) move({ ...cur().cut, [part]: value });
        else numbers();
      },
    }),
  ];
  return el(
    "div",
    { id: "pass" },
    el(
      "main",
      { id: "work" },
      el(
        "div",
        { id: "stage", class: "panel" },
        el(
          "div",
          { class: "lane", id: "l1" },
          el("div", { class: "heads" }),
          el("canvas", {
            id: "wave",
            role: "img",
            "aria-label":
              "The tracks as recorded. Drag the cut-out, cut-in and fade handles, or use the number fields.",
          }),
        ),
        el(
          "div",
          { class: "lane", id: "l2" },
          el("div", { class: "heads" }),
          el("canvas", { id: "res", role: "img", "aria-label": "The tracks as cut" }),
        ),
      ),
      el(
        "aside",
        { id: "side", class: "panel" },
        el("p", { id: "said" }),
        el("p", { id: "check" }),
        el("p", { id: "score" }),
        el(
          "div",
          { id: "nums" },
          ...field("nout", "Cut out", "cut_out"),
          ...field("nback", "Cut in", "cut_in"),
          ...field("nfade", "Fade", "fade"),
          el("span", { id: "takes" }),
          button("Reset", () => move({ ...cur().was }), { id: "reset" }),
        ),
        el("input", {
          id: "note",
          type: "text",
          hidden: true,
          placeholder: "Note on the marker (optional)",
          "aria-label": "Note on the marker",
          onchange: (e) => mark(e.target.value.trim()),
        }),
      ),
    ),
    el("section", { id: "done", class: "panel", hidden: true }),
    scores.node,
  );
}

// How cuts are played, which goes with the settings.
export const listening = () =>
  el(
    "details",
    { id: "likes" },
    el("summary", {}, "How cuts are played"),
    el(
      "div",
      {},
      choice("around", "Seconds around each cut", [1, 1.5, 2, 3].map((n) => [n, `${n} s`])),
      choice("order", "Order", [
        ["episode", "Episode order"],
        ["sure", "Highest score first"],
        ["unsure", "Least sure first"],
      ]),
      choice("theme", "Colours", [
        ["system", "As the system"],
        ["dark", "Dark"],
        ["light", "Light"],
      ]),
      toggle("play_before", "Play it before the cut too"),
      toggle("play_after_drag", "Play again after I drag"),
      toggle("tape", "Tape measure"),
    ),
  );

// What stays at the bottom of the window.
function controls() {
  const key = (name, text, hint, act, more) => {
    const node = button(text, act, { id: name, ...more });
    node.append(el("small", {}, hint));
    return node;
  };
  return [
    el(
      "div",
      { id: "bar", class: "panel" },
      key("again", "Play", "Space", () => play()),
      key("prev", "Back", "Left", () => go(-1)),
      key("skip", "Next", "Right", () => go(1)),
      key("mark", "Marker", "M", () => mark(), { "aria-pressed": "false" }),
      el("span", { class: "gap" }),
      key("rej", "Reject", "R", () => answer("rejected"), { class: "b no" }),
      key("acc", "Accept", "Enter", () => answer("accepted"), { class: "b go" }),
    ),
  ];
}

function pull() {
  const wave = $("wave");
  const place = (e) => {
    const box = wave.getBoundingClientRect();
    return [e.clientX - box.left, e.clientY - box.top, box.width];
  };
  wave.addEventListener("pointermove", (e) => {
    const [px, py, w] = place(e);
    const v = picture();
    if (!drag) {
      wave.style.cursor = grab(wave, v, px, py) ? "ew-resize" : "default";
      return;
    }
    const t = v.from + (px / w) * (v.to - v.from);
    const cut = { ...drag.cut };
    if (drag.part === "cut_out")
      cut.cut_out = Math.max(v.from + cut.fade / 2, Math.min(t, cut.cut_in - 0.02));
    if (drag.part === "cut_in")
      cut.cut_in = Math.min(v.to - cut.fade / 2, Math.max(t, cut.cut_out + 0.02));
    const longest = 2 * Math.min(cut.cut_out - v.from, v.to - cut.cut_in);
    if (drag.part === "fade_out") cut.fade = 2 * (cut.cut_out - t);
    if (drag.part === "fade_in") cut.fade = 2 * (t - cut.cut_in);
    cut.fade = Math.max(0.01, Math.min(cut.fade, longest));
    drag.cut = cut;
    drag.moved = true;
    numbers();
    draw();
  });
  wave.addEventListener("pointerdown", (e) => {
    const [px, py] = place(e);
    const part = grab(wave, picture(), px, py);
    if (!part) return;
    e.preventDefault();
    wave.setPointerCapture(e.pointerId);
    stopSound();
    lights();
    drag = { part, cut: { ...cur().cut }, moved: false };
  });
  const drop = () => {
    if (!drag) return;
    const { cut, moved } = drag;
    if (moved) move(cut);
    else drag = null;
  };
  wave.addEventListener("pointerup", drop);
  wave.addEventListener("pointercancel", () => {
    drag = null;
    numbers();
    draw();
  });
}

const KEYS = {
  enter: () => answer("accepted"),
  r: () => answer("rejected"),
  m: () => mark(),
  " ": () => play(),
  arrowleft: () => go(-1),
  arrowright: () => go(1),
  t: () => like("tape", !likes().tape),
  1: () => play("before"),
  2: () => play("after"),
};
addEventListener("keydown", (e) => {
  if (!root || document.querySelector("dialog[open]")) return;
  const typing = e.target.matches("input:not([type=checkbox],[type=range]),select");
  const key = e.key.toLowerCase();
  // The arrows move a slider, and everything else goes on as usual: it can be moved and played.
  if (e.target.matches("input[type=range]") && key.startsWith("arrow")) return;
  if (e.ctrlKey || e.metaKey || e.altKey || typing || e.target.matches("summary")) return;
  // A button that was tabbed to does its own thing.
  if (e.target.matches("button") && (key === "enter" || key === " ") && !e.target.closest("#bar"))
    return;
  if (!KEYS[key]) return;
  e.preventDefault();
  if (!e.repeat) KEYS[key]();
});

// ---- the tab

const size = new ResizeObserver(redraw);

export function start(bench, bottom) {
  scores = panel({
    place,
    pick: (id) => open("cuts", id, true),
    through,
    walking: () => walk,
    fold: (on) => like("scores", on),
    strict: async (share) => {
      await like("wrong", share);
      if (await change("state")) update();
    },
  });
  root = build();
  foot = bottom;
  bench.replaceChildren(root);
  foot.replaceChildren(...controls());
  pull();
  size.observe($("stage"));
}

export function stop() {
  size.disconnect();
  quiet();
  drag = null;
  root = null;
  foot = null;
}

export const place = () => at;
export function pick(id) {
  at = id;
  walk = null;
}

export function quiet() {
  stopSound();
  if (root) lights();
}

export function redraw() {
  if (!root) return;
  scores.draw();
  if (!cur()) return;
  heads();
  draw();
}

// The tracks may be something else now.
export function reload() {
  pieces.clear();
  taken = null;
}

export function forget() {
  reload();
  at = null;
  spot = 0;
  walk = null;
}
