// The fast pass: hear each cut before and after, move its edges, accept or reject.
import { ask, attempt, button, change, el, say, state } from "/app.js";
import { drawAfter, drawBefore, grab, layout, readColours } from "/draw.js";
import * as editor from "/editor.js";
import { FIT, go as open, key, once, shows, tracks, tuner, update } from "/editor.js";
import { name, paragraphs, set } from "/lines.js";
import { panel, stateOf } from "/scores.js";

let root = null; // the tab's part of the page while it is open
let foot = null; // and what stays at the bottom of the window
let at = null; // the id of the cut on screen, or null once all are answered
let scores = null; // the scores of all cuts, under the timeline
let spot = 0; // where in the episode the last one was
let drag = null; // {id, part, cut} while an edge is dragged
let left = { of: "", out: new Set() }; // which cuts of a unit are left out for now, and of which one
let context = null;
let playing = null; // {which, source, begun, from, map}
let turn = 0; // counts plays, so an old one cannot go on
const pieces = new Map(); // what is loaded around each cut

const $ = (id) => root?.querySelector(`#${id}`) || foot?.querySelector(`#${id}`);
const project = () => state.project;
const likes = () => state.preferences;
const cuts = () => project().cuts;
const cur = () => cuts().find((c) => c.id === at);
const percent = (c) => Math.round(c.score * 100);

// ---- cuts that are heard together

const MOST = 4; // cuts in a unit

// Cuts so close that one is heard while another is played are one unit (P5): what becomes of one
// changes how the others sound. A long row of them is parted where they are furthest apart.
function part(row) {
  if (row.length <= MOST) return [row];
  const apart = row.slice(1).map((c, i) => c.was.cut_out - row[i].was.cut_in);
  const at = apart.indexOf(Math.max(...apart)) + 1;
  return [...part(row.slice(0, at)), ...part(row.slice(at))];
}

let known = { of: null, around: 0, units: [] };
function units() {
  const { around } = likes();
  if (known.of === cuts() && known.around === around) return known.units;
  const rows = [];
  let end = -Infinity;
  for (const c of [...cuts()].sort((a, b) => a.was.cut_out - b.was.cut_out)) {
    if (c.was.cut_out - end <= around) rows.at(-1).push(c);
    else rows.push([c]);
    end = Math.max(end, c.was.cut_in);
  }
  known = { of: cuts(), around, units: rows.flatMap(part) };
  return known.units;
}
const unit = () => units().find((u) => u.some((c) => c.id === at));
const starts = (u) => u[0].cut.cut_out;

// The cuts of the one on screen that are left out for now. Going back to one that was answered
// shows what was answered, unless all of it was rejected.
function out() {
  const now = unit();
  const of = now.map((c) => c.id).join(" ");
  if (left.of !== of) {
    const no = now.filter((c) => c.decision === "rejected").map((c) => c.id);
    left = { of, out: new Set(no.length < now.length ? no : []) };
  }
  return left.out;
}

const edges = (c) => (drag?.id === c.id ? drag.cut : c.cut);
const touch = (a, b) => a.cut_out - a.fade / 2 < b.cut_in + b.fade / 2 && b.cut_out - b.fade / 2 < a.cut_in + a.fade / 2;

// Every cut that is made between two moments: the ones on screen that are not left out, and any
// other that was accepted.
function made(from, to) {
  const now = unit();
  const own = now.filter((c) => !out().has(c.id)).map(edges);
  const other = cuts()
    .filter((c) => !now.includes(c) && (c.auto || c.decision === "accepted"))
    .map((c) => c.cut)
    .filter((c) => c.cut_out - c.fade / 2 > from && c.cut_in + c.fade / 2 < to && !own.some((o) => touch(o, c)));
  return [...own, ...other].sort((a, b) => a.cut_out - b.cut_out);
}

// ---- which one is next

const waits = (c) => stateOf(c) === "open";
function queue() {
  const open = units().filter((u) => u.some(waits));
  // One is as sure as its weakest cut.
  const score = (u) => Math.min(...u.map((c) => c.score));
  if (likes().order === "sure") open.sort((a, b) => score(b) - score(a));
  if (likes().order === "unsure")
    open.sort((a, b) => Math.abs(score(a) - 0.5) - Math.abs(score(b) - 0.5));
  return open;
}

let walk = null; // the state whose cuts are gone through, if it is not the ones to go

// Which cut of a unit is worked on when it comes up.
const first = (u, is = "open") => (u.find((c) => stateOf(c) === is) || u[0]).id;

function next() {
  const now = unit();
  const after = (of) => of.find((u) => now && starts(u) > starts(now));
  const same = walk && after(units().filter((u) => u.some((c) => stateOf(c) === walk)));
  if (same) {
    at = first(same, walk);
    return;
  }
  walk = null;
  const open = queue();
  const later = likes().order === "episode" ? after(open) : undefined;
  const to = later || open[0];
  at = to ? first(to) : null;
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

const view = (u) => {
  const beside = likes().around + 0.35;
  const low = (of) => Math.min(...u.map(of));
  const high = (of) => Math.max(...u.map(of));
  return [
    Math.max(0, Math.min(low((c) => c.was.cut_out) - beside, low((c) => c.gap[0]) - 0.25)),
    Math.min(project().length, Math.max(high((c) => c.was.cut_in) + beside, high((c) => c.gap[1]) + 0.25)),
  ];
};
// What is played of it.
const span = (u, piece) => [
  Math.max(piece.from, Math.min(...u.map((c) => edges(c).cut_out)) - likes().around),
  Math.min(piece.to, Math.max(...u.map((c) => edges(c).cut_in)) + likes().around),
];

function load(u) {
  const [from, to] = view(u);
  const name = u.map((c) => c.id).join(" ");
  // While the settings change, a cut moves a little and what is loaded still covers it.
  const beside = likes().around;
  for (const piece of pieces.values()) {
    if (piece.name !== name || !piece.ready || piece.beside !== beside) continue;
    const [a, b] = [Math.min(...u.map((c) => c.cut.cut_out)), Math.max(...u.map((c) => c.cut.cut_in))];
    if (piece.from <= Math.max(0, a - beside) && piece.to >= Math.min(project().length, b + beside)) return piece;
  }
  const key = `${name}: ${from} ${to}`;
  if (!pieces.has(key)) {
    const piece = { name, from, to, beside, ready: false, audio: {}, words: [], breaths: [] };
    // Dragging can bring in a little more than is shown.
    piece.start = Math.max(0, from - 1);
    piece.loading = (async () => {
      const [around, sounds, ...sound] = await Promise.all([
        ask("around", { from, to }),
        editor.sounds(piece.start, to + 1, Math.round((to + 1 - piece.start) * 200)),
        ...tracks().map((t) => ask("audio", { track: t.index, from: piece.start, to: to + 1 })),
      ]);
      Object.assign(piece, around);
      piece.sounds = sounds;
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

// The track as it will sound with these cuts, between two moments of the recording. Each stretch
// that stays fades over into the next.
function edited(piece, made, track, from, to) {
  const rate = project().rate;
  const n = (seconds) => Math.round(seconds * rate);
  const gone = made.reduce((t, c) => t + n(c.cut_in) - n(c.cut_out), 0);
  const all = piece.audio[track] || empty;
  const out = new Float32Array(Math.max(1, n(to) - n(from) - gone));
  let start = n(from);
  let fade = 0; // of the cut before this stretch
  let shift = n(from); // where it goes, from where it was
  for (const cut of [...made, null]) {
    const next = cut ? n(cut.fade) : 0;
    const end = cut ? n(cut.cut_out) - Math.floor(next / 2) + next : n(to);
    for (let i = start; i < end; i++) {
      let gain = 1;
      if (i - start < fade) gain *= Math.sin((((i - start + 0.5) / fade) * Math.PI) / 2);
      if (end - i <= next) gain *= Math.sin((((end - i - 0.5) / next) * Math.PI) / 2);
      out[i - shift] += (all[i - n(piece.start)] || 0) * gain;
    }
    if (!cut) break;
    start = n(cut.cut_in) - Math.floor(next / 2);
    shift += n(cut.cut_in) - n(cut.cut_out);
    fade = next;
  }
  return out;
}

// Where a moment of the recording is once cut, and what is heard at a moment after that.
const cutTo = (made, t) =>
  t - made.reduce((sum, c) => sum + Math.max(0, Math.min(t, c.cut_in) - c.cut_out), 0);
const cutFrom = (made, t) => made.reduce((now, c) => (now > c.cut_out ? now + c.cut_in - c.cut_out : now), t);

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
  const piece = load(unit());
  if (!piece.ready) await attempt(() => piece.loading);
  if (mine !== turn || !piece.ready || !cur() || load(unit()) !== piece) return;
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
    const [from, to] = span(unit(), piece);
    const now = made(from, to);
    const parts = tracks().map((t) =>
      which === "after" ? edited(piece, now, t.index, from, to) : take(piece, t.index, from, to),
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
  taken ??= JSON.stringify([at, unit()?.map((c) => c.cut)]);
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
    const changed = taken !== JSON.stringify([at, unit()?.map((c) => c.cut)]);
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
  const now = unit();
  const piece = load(now);
  const [from, to] = [piece.from, piece.to];
  const cuts = now.map((c) => ({ id: c.id, cut: edges(c), on: !out().has(c.id), now: c.id === at }));
  const all = made(from, to);
  const names = now.flatMap((c) => [c.who, ...c.also]);
  const gaps = new Map(now.map((c) => [c.gap.join(" "), c.gap]));
  // A cut moves nothing in the sound while it is only played, so that is worked out once.
  const key = JSON.stringify([from, to, all]);
  if (piece.cut?.key !== key) piece.cut = { key, sound: new Map() };
  const { sound } = piece.cut;
  return {
    from,
    to,
    tracks: tracks(),
    about: tracks().filter((t) => names.includes(t.name)).map((t) => t.index),
    tape: likes().tape,
    room: matchMedia(FIT).matches ? $("stage").clientHeight - 6 : 0,
    cuts,
    made: all,
    gaps: [...gaps.values()].map((gap) => ({ at: gap, left: cutTo(all, gap[1]) - cutTo(all, gap[0]) })),
    after: (t) => cutTo(all, t),
    breaths: piece.breaths,
    take: (...a) => take(piece, ...a),
    mode: likes().sound,
    sound: (track) => piece.sounds?.get(track),
    edited(track) {
      if (!piece.ready) return empty;
      if (!sound.has(track)) sound.set(track, edited(piece, all, track, from, to));
      return sound.get(track);
    },
    playing: playing?.which,
    head: head(),
  };
}

// What is heard now, as a moment of the recording.
const heard = (v) => (v.playing === "after" ? cutFrom(v.made, v.head) : v.head);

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
    editor.at(heard(v) ?? edges(cur()).cut_out);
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
          const part = v.take(v.tracks[i].index, heard(v) - 0.03, heard(v) + 0.02);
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
const seconds = (c) => (c.gap[1] - c.gap[0]).toFixed(1);
// The cut of an um also shortens the pause it is in, if that is a long one (Q1).
const long = (c) => project().style.shorten_pauses && c.gap[1] - c.gap[0] > project().style.pauses.leave + 1;
export const title = (c) =>
  c.kind !== "um" ? `Pause of ${seconds(c)} s` : `${who(c)}, um${long(c) ? ` in a pause of ${seconds(c)} s` : ""}`;
export const done = { accepted: "accepted", rejected: "rejected", auto: "accepted automatically", open: "not answered" };

// Which words a cut takes out as ums. Whisper stretches words over the silence beside them, so the
// time of one alone may point at its neighbour.
const isUm = (text) => /^(um+|uh+|uhm|erm)$/.test(text.toLowerCase().replace(/[^a-z]/g, ""));
export function goes(c, words) {
  const names = [c.who, ...c.also];
  const middle = ([, , a, b]) => (a + b) / 2;
  const { cut_out, cut_in } = c.was;
  const inside = words.filter((w) => middle(w) > cut_out && middle(w) < cut_in);
  const ums = words.filter((w) => isUm(w[1]) && names.includes(project().tracks[w[0]].name) && w[2] < cut_in && w[3] > cut_out);
  const sure = ums.filter((w) => inside.includes(w));
  return sure.length ? sure : ums.length ? ums : inside;
}

function said() {
  const box = $("said");
  const piece = load(unit());
  if (!piece.ready) {
    box.textContent = "...";
    return;
  }
  box.replaceChildren();
  const mark = (c, text) => el("mark", { class: out().has(c.id) ? "out" : null }, text);
  const ums = new Map();
  for (const c of unit()) if (c.kind === "um") for (const word of goes(c, piece.words)) ums.set(word, c);
  const pauses = unit().filter((c) => c.kind !== "um");
  const pause = (to, before) => {
    while (pauses.length && pauses[0].gap[1] < before) to.append(mark(pauses[0], `${seconds(pauses.shift())} s pause`), " ");
  };
  const show = (i) => {
    const [, text, a, b] = piece.words[i];
    const word = el("span", {});
    pause(word, (a + b) / 2);
    const um = ums.get(piece.words[i]);
    word.append(um ? mark(um, text) : text);
    return word;
  };
  for (const turn of paragraphs(piece.words)) box.append(name(turn.track), " ", ...set(piece.words, turn, show));
  pause(box, Infinity);
}

// The cuts that are heard together, each to be left out by itself.
function several() {
  const now = unit();
  const row = $("several");
  row.hidden = now.length < 2;
  if (now.length < 2) return;
  const before = row.contains(document.activeElement) && document.activeElement.name;
  row.replaceChildren(
    el("p", { class: "soft" }, "Heard together, so answered together. X leaves one out."),
    ...now.map((c) =>
      el(
        "div",
        { class: `one${c.id === at ? " now" : ""}` },
        el("input", {
          type: "checkbox",
          name: `cut-${c.id}`,
          checked: !out().has(c.id),
          "aria-label": `Make this cut: ${title(c)}`,
          onchange: () => turnOff(c.id),
        }),
        button(title(c), () => work(c.id), { class: "", "aria-pressed": String(c.id === at) }),
      ),
    ),
  );
  if (before) row.querySelector(`[name="${before}"]`)?.focus();
}

// Works on another cut of those on screen: its numbers, its marker and its score.
function work(id) {
  at = id;
  render(false, true);
}
function other(by) {
  const now = cur() && unit();
  const to = now?.[now.findIndex((c) => c.id === at) + by];
  if (to) work(to.id);
}

// Leaves a cut out, or puts it back, and plays what that comes to.
function turnOff(id) {
  if (!cur() || unit().length < 2) return;
  const c = unit().find((c) => c.id === id);
  const without = out();
  if (without.has(id) && unit().some((o) => o.id !== id && !without.has(o.id) && touch(o.cut, c.cut)))
    return say("It runs into the one beside it. Move an edge first."), several();
  if (!without.delete(id)) without.add(id);
  work(id);
  if (likes().play_after_drag) play("after");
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
  const { cut_out, cut_in, fade } = edges(cur());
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

// Accepts what is on screen: the ones that are left out are rejected.
const answer = (decision) =>
  here(async () => {
    stopSound();
    const all = unit().map((c) => ({ id: c.id, decision: out().has(c.id) ? "rejected" : decision }));
    if (await change("answer", all)) {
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
  const now = cur() && unit();
  const all = units().filter((u) => !walk || u === now || u.some((c) => stateOf(c) === walk));
  const to = all[(now ? all.indexOf(now) : all.length) + by];
  if (!to) return;
  at = first(to, walk ?? "open");
  update(true);
}

// Something else is to be seen on the tracks. What is loaded may lack it.
export function look() {
  for (const piece of pieces.values()) {
    if (!piece.ready || piece.sounds.size) continue;
    const [from, to] = [piece.start, piece.to + 1];
    attempt(() => editor.sounds(from, to, Math.round((to - from) * 200))).then((all) => {
      if (all) piece.sounds = all;
      draw();
    });
  }
  draw();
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

// `same` if it is still the same cuts, and what is played goes on.
export function render(autoplay, same = false) {
  if (!root) return;
  // The last one may have gone with a longer part, or a new one may have come.
  if (!cur()) at = nearest();
  const c = cur();
  if (!same) {
    stopSound();
    lights();
  }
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
  const now = unit();
  const places = now.map((u) => cuts().indexOf(u) + 1).sort((a, b) => a - b);
  const last = places.length > 1 ? `s ${places[0]} ${places.length > 2 ? "to" : "and"} ${places.at(-1)}` : ` ${places[0]}`;
  const all = [...new Set(now.map(title))];
  const titles = all.length === 1 && now.length > 1 ? `${now.length} times ${all[0]}` : all.join(" and ");
  editor.where(`Cut${last} of ${cuts().length}: ${titles}`, tally);
  if (!playing) editor.at(c.cut.cut_out);
  $("mark").setAttribute("aria-pressed", String(c.marker !== null));
  $("note").hidden = c.marker === null;
  if (document.activeElement !== $("note")) $("note").value = c.marker || "";
  numbers();
  judge(c);
  several();
  said();
  heads();
  draw();
  const piece = load(now);
  if (!piece.ready)
    attempt(async () => {
      await piece.loading;
      if (!root || !cur() || load(unit()) !== piece) return;
      said();
      draw();
    });
  const soon = queue().find((u) => u !== now && starts(u) > starts(now));
  if (soon) load(soon);
  if (autoplay) play();
}

// The first cut without an answer from where the person was, or null if there is none.
function nearest() {
  const open = queue();
  const to = open.find((u) => u.at(-1).cut.cut_out >= spot) || open[0];
  return to ? first(to) : null;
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
        el("div", { id: "several", role: "group", "aria-label": "Cuts that are heard together" }),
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
    // It stops at the cut beside it.
    let [from, to] = [v.from, v.to];
    for (const { id, cut: one, on } of v.cuts) {
      if (id === drag.id || !on) continue;
      if (one.cut_in < cut.cut_in) from = Math.max(from, one.cut_in + one.fade / 2 + 0.01);
      else to = Math.min(to, one.cut_out - one.fade / 2 - 0.01);
    }
    if (drag.part === "cut_out")
      cut.cut_out = Math.max(from + cut.fade / 2, Math.min(t, cut.cut_in - 0.02));
    if (drag.part === "cut_in")
      cut.cut_in = Math.min(to - cut.fade / 2, Math.max(t, cut.cut_out + 0.02));
    const longest = 2 * Math.min(cut.cut_out - from, to - cut.cut_in);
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
    const on = grab(wave, picture(), px, py);
    if (!on) return;
    e.preventDefault();
    wave.setPointerCapture(e.pointerId);
    stopSound();
    lights();
    if (on.id !== at) work(on.id);
    drag = { id: on.id, part: on.part, cut: { ...cur().cut }, moved: false };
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
  arrowup: () => other(-1),
  arrowdown: () => other(1),
  x: () => cur() && turnOff(at),
  arrowleft: () => go(-1),
  arrowright: () => go(1),
  t: () => like("tape", !likes().tape),
  1: () => play("before"),
  2: () => play("after"),
};
addEventListener("keydown", (e) => root && editor.press(e, KEYS));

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
