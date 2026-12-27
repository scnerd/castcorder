// The fast pass: hear each cut before and after, move its edges, accept or reject. And the same for
// sounds that someone makes while not talking, one speaker at a time (N5).
import { ask, attempt, button, change, el, say, state } from "/app.js";
import { drawAfter, drawBefore, grab, layout, readColours } from "/draw.js";
import * as editor from "/editor.js";
import { FIT, go as open, key, once, shows, tracks, tuner, update } from "/editor.js";
import { name, paragraphs, set } from "/lines.js";
import { cutFrom, cutTo, edited, fades, fadesIn, fadesOut, fadeTo, on, reach, steps, touch, withFades } from "/removal.js";
import { isScored, panel, stateOf } from "/scores.js";
import { again as tips } from "/tips.js";

let mode = "cuts"; // or "sounds": which of the two tabs this is now
let everyone = false; // whether the other speakers are heard with a sound
let root = null; // the tab's part of the page while it is open
let foot = null; // and what stays at the bottom of the window
let at = null; // the id of the cut on screen, or null once all are answered
let scores = null; // the scores of all cuts, under the timeline
let spot = 0; // where in the episode the last one was
let drag = null; // {id, part, track, cut} while an edge is dragged, of one track if it is by itself
const apart = new Set(); // the cuts whose speakers are unlocked, though they may not have been moved yet
let left = { of: "", out: new Set() }; // which cuts of a unit are left out for now, and of which one
let context = null;
let playing = null; // {which, source, begun, from, map}
let turn = 0; // counts plays, so an old one cannot go on
const pieces = new Map(); // what is loaded around each cut

const $ = (id) => root?.querySelector(`#${id}`) || foot?.querySelector(`#${id}`);
const project = () => state.project;
const likes = () => state.preferences;
const isSound = (c) => c.kind === "noise";
let sorted = { of: null }; // the cuts of each tab
function cuts() {
  const of = project().cuts;
  if (sorted.of !== of) sorted = { of, sounds: of.filter(isSound), cuts: of.filter((c) => !isSound(c)) };
  return sorted[mode];
}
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
  const all = [...cuts()].sort((a, b) => a.was.cut_out - b.was.cut_out);
  let end = -Infinity;
  for (const c of all) {
    // Each sound is a question by itself.
    if (!isSound(c) && c.was.cut_out - end <= around) rows.at(-1).push(c);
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

// All that a cut does, on every track.
const shape = (c) => ({ ...c.cut, own: c.own, quiet: c.quiet ? names(c) : null });
const names = (c) => [c.who, ...c.also].filter(Boolean);
const edges = (c) => (drag?.id === c.id ? drag.cut : shape(c));
const isApart = (c) => !c.quiet && (apart.has(c.id) || Object.keys(c.own).length > 0);
// The tracks that are heard and seen.
const present = () => (mode === "sounds" && !everyone && cur() ? tracks().filter((t) => names(cur()).includes(t.name)) : tracks());
// The track whose edges are those of the cut itself. The others go by it, or have their own.
const main = (c) => (tracks().find((t) => names(c).includes(t.name)) || tracks()[0]).name;

// Every cut that is made between two moments: the ones on screen that are not left out, and any
// other that was accepted.
function made(from, to) {
  const now = unit();
  const own = now.filter((c) => !out().has(c.id)).map(edges);
  const other = project()
    .cuts.filter((c) => !now.includes(c) && (c.auto || c.decision === "accepted"))
    .map(shape)
    .filter((c) => (c.quiet ? reach(c)[1] > from && reach(c)[0] < to : reach(c)[0] > from && reach(c)[1] < to) && !own.some((o) => touch(o, c, tracks())));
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
function through(state) {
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

// How far a cut goes that falls elsewhere on some tracks.
const far = (c) => (Object.keys(c.own).length ? reach(shape(c)) : [c.was.cut_out, c.was.cut_in]);
const view = (u) => {
  const beside = likes().around + 0.35;
  const low = (of) => Math.min(...u.map(of));
  const high = (of) => Math.max(...u.map(of));
  return [
    Math.max(0, Math.min(low((c) => c.was.cut_out) - beside, low((c) => far(c)[0]) - beside, low((c) => c.gap[0]) - 0.25)),
    Math.min(project().length, Math.max(high((c) => c.was.cut_in) + beside, high((c) => far(c)[1]) + beside, high((c) => c.gap[1]) + 0.25)),
  ];
};
// What a cut does on the tracks that it does something on.
const sides = (cut) => tracks().map((t) => on(cut, t.name)).filter(Boolean);
// What is played of it. The quiet that goes with a sound is not worth hearing.
const span = (u, piece) => {
  const all = mode === "sounds" ? [u[0].gap] : u.flatMap((c) => sides(edges(c)).map((e) => [e.cut_out, e.cut_in]));
  return [
    Math.max(piece.from, Math.min(...all.map(([from]) => from)) - likes().around),
    Math.min(piece.to, Math.max(...all.map(([, to]) => to)) + likes().around),
  ];
};

function load(u) {
  const [from, to] = view(u);
  const name = u.map((c) => c.id).join(" ");
  // While the settings change, a cut moves a little and what is loaded still covers it.
  const beside = likes().around;
  for (const piece of pieces.values()) {
    if (piece.name !== name || !piece.ready || piece.beside !== beside) continue;
    const [a, b] = [Math.min(...u.flatMap((c) => sides(shape(c)).map((e) => e.cut_out))), Math.max(...u.flatMap((c) => sides(shape(c)).map((e) => e.cut_in)))];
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

// A track as it will sound with these cuts.
const cut = (piece, made, { index, name }, from, to) =>
  edited(piece.audio[index] || empty, piece.start, project().rate, steps(made, name), from, to);

function stopSound() {
  turn++;
  if (playing) {
    playing.source.onended = null;
    playing.source.stop();
  }
  playing = null;
}

async function play(only) {
  // Without the sound there is nothing to hear if nobody else is.
  if (mode === "sounds" && !everyone) only = "before";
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
    const parts = present().map((t) =>
      which === "after" ? cut(piece, now, t, from, to) : take(piece, t.index, from, to),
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
    tuner.say(root && now && now.decision !== "open" ? `You already ${now.decision} this cut, so it does not change.` : "");
    // Unless the person went elsewhere meanwhile.
    if (was && !now && at === was.id) {
      const far = (c) => Math.abs(c.cut.cut_out - was.cut.cut_out);
      at = [...cuts()].sort((a, b) => far(a) - far(b))[0]?.id ?? null;
      if (root && at !== null) tuner.say("That cut is no longer suggested. This is the nearest one.");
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
  const of = project().cuts.filter((c) => c.kind === kind);
  const near = cur()?.cut.cut_out ?? 0;
  const to =
    of.find((c) => c.decision === "open" && c.cut.cut_out > near) ||
    of.find((c) => c.decision === "open") ||
    of[0];
  if (!to) return say(`These settings find no ${KINDS[kind]}.`);
  tuner.say("");
  open(tabOf(to), to.id, true);
}

// ---- pictures

function picture() {
  const now = unit();
  const piece = load(now);
  const [from, to] = [piece.from, piece.to];
  const cuts = now.map((c) => ({ id: c.id, cut: edges(c), on: !out().has(c.id), now: c.id === at, main: isApart(c) ? main(c) : null }));
  const all = made(from, to);
  const about = now.flatMap(names);
  // Around an um that someone talks over there is no gap.
  const gaps = new Map(now.filter((c) => !c.quiet && !c.was_quiet).map((c) => [c.gap.join(" "), c.gap]));
  // A cut moves nothing in the sound while it is only played, so that is worked out once.
  const key = JSON.stringify([from, to, all]);
  if (piece.cut?.key !== key) piece.cut = { key, sound: new Map() };
  const { sound } = piece.cut;
  return {
    from,
    to,
    tracks: present(),
    about: tracks().filter((t) => about.includes(t.name) || now.some((c) => c.id === at && isApart(c))).map((t) => t.index),
    tape: likes().tape,
    room: matchMedia(FIT).matches ? $("stage").clientHeight - 6 : 0,
    cuts,
    made: all,
    gaps: [...gaps.values()].map((gap) => ({ at: gap, left: cutTo(all, gap[1]) - cutTo(all, gap[0]) })),
    after: (t) => cutTo(all, t),
    steps: (track) => steps(all, track.name),
    breaths: piece.breaths,
    take: (...a) => take(piece, ...a),
    mode: likes().sound,
    sound: (track) => piece.sounds?.get(track),
    edited(track) {
      if (!piece.ready) return empty;
      if (!sound.has(track.index)) sound.set(track.index, cut(piece, all, track, from, to));
      return sound.get(track.index);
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
          const at = Math.round((v.head - v.from) * project().rate);
          const near = Math.round(project().rate / 40);
          const part =
            which === "after"
              ? v.edited(v.tracks[i]).subarray(Math.max(0, at - near), at + near)
              : v.take(v.tracks[i].index, v.head - 0.03, v.head + 0.02);
          for (const s of part) top = Math.max(top, Math.abs(s));
        }
        meter.style.setProperty("--v", Math.min(1, Math.sqrt(top) * 1.15));
      });
}

function heads() {
  if (!cur()) return;
  const v = picture();
  for (const [id, name, main] of [
    ["l1", mode === "sounds" && !everyone ? "As recorded" : "Before", true],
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

const KINDS = { um: "um", pause: "pause", noise: "sound" };
const kind = (c) => KINDS[c.kind];
const who = (c) => names(c).join(" and ");
const seconds = (c) => (c.gap[1] - c.gap[0]).toFixed(1);
// The cut of an um also shortens the pause it is in, if that is a long one (Q1).
const long = (c) => project().style.shorten_pauses && c.gap[1] - c.gap[0] > project().style.pauses.leave + 1;
export const title = (c) =>
  isSound(c) ? `${who(c)}, sound while not talking` : c.kind === "pause" ? `Pause of ${seconds(c)} s` : `${who(c)}, um${c.quiet || c.was_quiet ? " while someone else talks" : long(c) ? ` in a pause of ${seconds(c)} s` : ""}`;
// Which tab one is on.
export const tabOf = (c) => (isSound(c) ? "sounds" : "cuts");
// What the answers are called, and what has become of one.
const WORDS = { cuts: { accepted: "accepted", rejected: "rejected" }, sounds: { accepted: "removed", rejected: "kept" } };
export const outcome = (c) => {
  const words = WORDS[tabOf(c)];
  return { ...words, auto: `${words.accepted} automatically`, open: "not answered" }[stateOf(c)];
};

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
  if (mode === "sounds") {
    const out = project().left_out;
    box.replaceChildren(
      el("b", {}, "Would you keep this sound?"),
      out ? el("p", { class: "soft" }, `${out} more ${out === 1 ? "is" : "are"} already left out by your session.`) : "",
    );
    return;
  }
  const piece = load(unit());
  if (!piece.ready) {
    box.textContent = "...";
    return;
  }
  box.replaceChildren();
  const mark = (c, text) => el("mark", { class: out().has(c.id) ? "out" : null }, text);
  const ums = new Map();
  for (const c of unit()) if (c.kind === "um") for (const word of goes(c, piece.words)) ums.set(word, c);
  const pauses = unit().filter((c) => c.kind === "pause");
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
    el("p", { class: "soft" }, "Answered together. X leaves one out."),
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
  if (without.has(id) && unit().some((o) => o.id !== id && !without.has(o.id) && touch(shape(o), shape(c), tracks())))
    return say("It overlaps the next cut. Move an edge first."), several();
  if (!without.delete(id)) without.add(id);
  work(id);
  if (likes().play_after_drag) play("after");
}

function judge(c) {
  const box = $("score");
  $("check").textContent = c.takes_sound
    ? "May cut a word."
    : c.unsure
      ? "May not be an um."
      : "";
  if (c.auto) {
    const { line } = project().auto[c.kind];
    box.textContent = `${mode === "sounds" ? "Removed" : "Accepted"} automatically: score ${percent(c)}, line at ${Math.round(line * 100)}.`;
    return;
  }
  if (c.decision !== "open") {
    box.textContent = `${c.unheard ? "Answered unheard: " : "You "}${outcome(c)}${c.unheard ? "" : " this one"}.`;
    return;
  }
  if (!isScored(c)) {
    box.textContent = "Never accepted automatically.";
    return;
  }
  const like = cuts().filter((o) => isScored(o) && o.decision !== "open" && !o.unheard && o.score >= c.score);
  const yes = like.filter((o) => o.decision === "accepted").length;
  box.textContent =
    `Score ${percent(c)}.` +
    (like.length
      ? ` You ${WORDS[mode].accepted} ${yes} of ${like.length} at this score or higher.`
      : "");
}

function numbers() {
  const cut = edges(cur());
  const { cut_out, cut_in } = cut;
  for (const [id, value] of [
    ["nout", cut_out],
    ["nback", cut_in],
    ["nfadeout", fades(cut)[0]],
    ["nfadein", fades(cut)[1]],
  ])
    if (document.activeElement !== $(id)) $(id).value = value.toFixed(2);
  $("takes").textContent = `${cur().quiet ? "Silences" : "Takes out"} ${(cut_in - cut_out).toFixed(2)} s`;
}

// How the tracks go together: all alike, each by itself, or only the one who says it.
function together() {
  const c = cur();
  const now = c.quiet ? "quiet" : isApart(c) ? "apart" : "alike";
  for (const way of ["alike", "apart", "quiet"]) $(way).setAttribute("aria-pressed", String(way === now));
  $("quiet").firstChild.textContent = `Silence ${who(c)} `;
  // A sound only goes from its own track, so there is nothing to choose.
  $("way").hidden = tracks().length < 2 || mode === "sounds";
  if ($("others")) {
    $("others").hidden = tracks().length < 2;
    $("others").setAttribute("aria-pressed", String(everyone));
  }
  $("l2").hidden = mode === "sounds" && !everyone;
  $("quiet").hidden = !c.who;
  $("fit").hidden = now !== "apart";
  const others = Object.entries(c.own).filter(([, own]) => Math.abs(own.by) >= 0.005);
  $("how").textContent =
    now === "quiet"
      ? "No time is cut."
      : now === "alike"
        ? ""
        : others.length
          ? `${others.map(([name, { by }]) => `${name} ${Math.abs(by).toFixed(2)} s ${by > 0 ? "later" : "earlier"}`).join(", ")}. Speakers stay in sync.`
          : "Drag each speaker's edges. Speakers stay in sync.";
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
    const { cut_out, cut_in, fade, longer, own } = cut;
    const ok = await change("adjust", { id: c.id, cut_out, cut_in, fade, longer, ...(own && !c.quiet ? { own } : {}) });
    drag = null;
    update();
    if (ok && replay && likes().play_after_drag) play("after");
  });

// Changes how the tracks go together, and plays what that comes to.
const way = (to) =>
  here(async (c) => {
    const now = c.quiet ? "quiet" : isApart(c) ? "apart" : "alike";
    if (tracks().length < 2 || isSound(c) || (to === "quiet" && !c.who)) return;
    // The same again goes back to where all are alike.
    if (to === now) to = "alike";
    if (to === now) return;
    const { cut_out, cut_in, fade, longer } = c.cut;
    const quiet = to === "quiet";
    const heard = c.quiet || quiet || Object.keys(c.own).length > 0;
    if (heard) {
      const cut = { cut_out, cut_in, fade: quiet ? Math.min(fade, cut_in - cut_out) : fade, longer };
      if (!(await change("adjust", { id: c.id, ...cut, own: {}, quiet }))) return;
    }
    if (to === "apart") apart.add(c.id);
    else apart.delete(c.id);
    update();
    if (heard && likes().play_after_drag) play("after");
  });

// Moves the cut to where it takes the least from each of the others.
const fit = () =>
  here(async (c) => {
    const others = tracks().map((t) => t.name).filter((name) => name !== main(c) && !names(c).includes(name));
    if (!others.length || !(await change("fit", { id: c.id, tracks: others }))) return;
    apart.add(c.id);
    update();
    if (likes().play_after_drag) play("after");
  });

// Hears the others with a sound, or not.
function company() {
  if (mode !== "sounds" || !cur()) return;
  everyone = !everyone;
  render(true);
}

const reset = () =>
  here(async (c) => {
    apart.delete(c.id);
    if (!(await change("adjust", { id: c.id, ...c.was, own: {}, quiet: c.was_quiet }))) return;
    update();
    if (likes().play_after_drag) play("after");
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
function look() {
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
function render(autoplay, same = false) {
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
  const tally = `${count("accepted")} ${WORDS[mode].accepted}${auto}, ${count("rejected")} ${WORDS[mode].rejected}, ${count("open")} to go`;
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
  editor.where(mode === "sounds" ? `Sound${last} of ${cuts().length}: ${who(c)}. Keep it?` : `Cut${last} of ${cuts().length}: ${titles}`, tally);
  if (!playing) editor.at(c.cut.cut_out);
  $("mark").setAttribute("aria-pressed", String(c.marker !== null));
  $("note").hidden = c.marker === null;
  if (document.activeElement !== $("note")) $("note").value = c.marker || "";
  numbers();
  together();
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
    el("h2", {}, cuts().length ? `All ${mode} answered` : `No ${mode} found`),
    el(
      "p",
      { class: "soft" },
      cuts().length
        ? "To change an answer, go back or click a mark on the timeline."
        : "Change what is found in Settings.",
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
  const field = (id, text, change) => [
    el("label", { for: id }, text),
    el("input", {
      id,
      type: "number",
      step: 0.01,
      min: 0,
      onchange: (e) => {
        const value = e.target.valueAsNumber;
        if (Number.isFinite(value)) move(change(cur().cut, Math.max(0, value)));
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
          ...field("nout", "Cut out", (cut, cut_out) => ({ ...cut, cut_out })),
          ...field("nback", "Cut in", (cut, cut_in) => ({ ...cut, cut_in })),
          ...field("nfadeout", "Fade out", (cut, long) => withFades(cut, long, fades(cut)[1])),
          ...field("nfadein", "Fade in", (cut, long) => withFades(cut, fades(cut)[0], long)),
          el("span", { id: "takes" }),
          button("Reset", reset, { id: "reset" }),
        ),
        el(
          "div",
          { id: "way", role: "group", "aria-label": "How the speakers are cut" },
          key("alike", "Speakers locked", "", () => way("alike")),
          key("apart", "Unlocked", "U", () => way("apart")),
          key("quiet", "Silence", "Q", () => way("quiet"), { title: "Silences only this speaker, and takes out no time" }),
          key("fit", "Fit to quiet", "F", fit),
          el("p", { id: "how", "aria-live": "polite" }),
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
    el("summary", {}, "Playback"),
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
      toggle("play_before", "Play before and after"),
      toggle("play_after_drag", "Play after each change"),
      toggle("tape", "Show gap lengths"),
      tips(),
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
      ...(mode === "sounds" ? [key("others", "Other speakers", "O", company, { title: "Plays the others too, before and after" })] : []),
      el("span", { class: "gap" }),
      key("rej", mode === "sounds" ? "Keep" : "Reject", "R", () => answer("rejected"), { class: "b no" }),
      key("acc", mode === "sounds" ? "Remove" : "Accept", "Enter", () => answer("accepted"), { class: "b go" }),
    ),
  ];
}

// How far an edge can go on a track without running into the cut beside it.
function room(v, cut, track) {
  let [from, to] = [v.from, v.to];
  for (const { id, cut: one, on: made } of v.cuts) {
    const there = id !== drag.id && made && on(one, track);
    if (!there) continue;
    if (there.cut_in < cut.cut_in) from = Math.max(from, fadesIn(there)[1] + 0.01);
    else to = Math.min(to, fadesOut(there)[0] - 0.01);
  }
  return [from, to];
}

// Another length for the fade that is dragged, and none longer than there is room for on its side.
function faded(cut, t, from, to, most = Infinity) {
  if (drag.part === "fade_out") cut = fadeTo(cut, 0, Math.max(from, t), most);
  if (drag.part === "fade_in") cut = fadeTo(cut, 1, Math.min(to, t), most);
  const { fade, longer } = cut;
  return { fade, longer };
}

// The cut with the edge that is dragged at `t`.
function moved(v, t, cut) {
  const [from, to] = room(v, cut, main(cur()));
  let { cut_out, cut_in } = cut;
  const [before, after] = [cut_out - fadesOut(cut)[0], fadesIn(cut)[1] - cut_in];
  if (drag.part === "cut_out") cut_out = Math.max(from + before, Math.min(t, cut_in - 0.02));
  if (drag.part === "cut_in") cut_in = Math.min(to - after, Math.max(t, cut_out + 0.02));
  return { cut_out, cut_in, ...faded({ ...cut, cut_out, cut_in }, t, from, to, cut.quiet ? cut_in - cut_out : Infinity) };
}

// One track's own edges, dragged there. Both go together, as every track loses the same time.
function pulled(v, t, there) {
  const [from, to] = room(v, there, drag.track);
  let by = 0;
  if (drag.part === "cut_out") by = t - there.cut_out;
  if (drag.part === "cut_in") by = t - there.cut_in;
  by = Math.min(to - fadesIn(there)[1], Math.max(from - fadesOut(there)[0], by));
  const now = { ...there, cut_out: there.cut_out + by, cut_in: there.cut_in + by };
  return { by: now.cut_out - drag.cut.cut_out, ...faded(now, t, from, to) };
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
    if (drag.track) cut.own = { ...cut.own, [drag.track]: pulled(v, t, on(cut, drag.track)) };
    else Object.assign(cut, moved(v, t, cut));
    drag.cut = cut;
    drag.moved = true;
    numbers();
    draw();
  });
  wave.addEventListener("pointerdown", (e) => {
    const [px, py] = place(e);
    const over = grab(wave, picture(), px, py);
    if (!over) return;
    e.preventDefault();
    wave.setPointerCapture(e.pointerId);
    stopSound();
    lights();
    if (over.id !== at) work(over.id);
    drag = { id: over.id, part: over.part, track: over.track, cut: shape(cur()), moved: false };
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
  u: () => way("apart"),
  q: () => way("quiet"),
  o: company,
  f: fit,
  t: () => like("tape", !likes().tape),
  1: () => play("before"),
  2: () => play("after"),
};
addEventListener("keydown", (e) => root && editor.press(e, KEYS));

// ---- the tab

const size = new ResizeObserver(redraw);

function start(bench, bottom) {
  scores = panel({
    kinds: mode === "sounds" ? ["noise"] : ["um", "pause"],
    place,
    pick: (id) => open(mode, id, true),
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

function stop() {
  size.disconnect();
  quiet();
  drag = null;
  root = null;
  foot = null;
}

const place = () => at;
function pick(id) {
  at = id;
  walk = null;
}

function quiet() {
  stopSound();
  if (root) lights();
}

function redraw() {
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

function forget() {
  reload();
  apart.clear();
  everyone = false;
  at = null;
  spot = 0;
  walk = null;
}

// The two tabs. Each remembers where the person was.
const kept = { cuts: { at: null, spot: 0, walk: null }, sounds: { at: null, spot: 0, walk: null } };
function turnTo(to) {
  if (to === mode) return;
  kept[mode] = { at, spot, walk };
  mode = to;
  ({ at, spot, walk } = kept[mode]);
}
const tab = (name) =>
  Object.fromEntries(
    Object.entries({ start, stop, render, redraw, look, quiet, place, pick, through, forget }).map(([call, act]) => [
      call,
      (...given) => {
        turnTo(name);
        return act(...given);
      },
    ]),
  );
export const cutsTab = tab("cuts");
export const soundsTab = tab("sounds");

// Between which moments the tracks are shown, and from which it is played.
export function seen() {
  const piece = load(unit());
  return { from: piece.from, to: piece.to, start: span(unit(), piece)[0] };
}
