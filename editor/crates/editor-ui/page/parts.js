// The transcript: the whole episode is listened to and edited here like a document. The longer parts
// that may not belong in it come up one at a time (L1 to L11).
import { ask, attempt, button, change, el, show, state } from "/app.js";
import { clock } from "/draw.js";
import * as editor from "/editor.js";
import { key, once, update } from "/editor.js";
import * as listen from "/listen.js";
import { alone, back, isOut, land, made, route, stretch } from "/listen.js";
import { tabOf } from "/pass.js";
import { reach } from "/removal.js";
import { stateOf } from "/scores.js";
import * as strip from "/strip.js";
import * as text from "/words.js";
import { clear, tip } from "/tips.js";

const LONG = 25; // a part longer than this is played as its start and its end
const START = 10; // seconds of each
const END = 6;
const SPEEDS = [1, 1.25, 1.5, 1.75, 2];
const [SLOWEST, FASTEST] = [0.5, 5];
const LAST = 3; // seconds that are heard again

let root = null; // the tab's part of the page while it is open
let foot = null; // and what stays at the bottom of the window
let at = null; // the id of the part on screen, if any
let aside = false; // whether the person went elsewhere, so that no part comes up by itself
let spot = 0; // where in the episode the last one was
let held = null; // the marker whose note is being written, whatever plays meanwhile
let ahead = ""; // the note for the marker that is put down next
let shown = null; // the part and edges that were last brought on screen

const $ = (id) => root?.querySelector(`#${id}`) || foot?.querySelector(`#${id}`);
const project = () => state.project;
const parts = () => project().parts;
const cur = () => parts().find((p) => p.id === at);
const opened = () => parts().filter((p) => p.choice === "open");
const cutNow = () => JSON.stringify(made());

// ---- what was heard

let heard = []; // from when to when, in time order and never overlapping
let fresh = []; // what is not saved yet
let shownAt = 0; // when that was last shown

const joined = (all) => {
  const out = [];
  for (const [a, b] of all.sort((x, y) => x[0] - y[0]))
    if (out.length && a <= out.at(-1)[1] + 0.05) out.at(-1)[1] = Math.max(out.at(-1)[1], b);
    else out.push([a, b]);
  return out;
};
const without = (all, from, to) =>
  all.flatMap(([a, b]) => [[a, Math.min(b, from)], [Math.max(a, to), b]].filter(([x, y]) => y - x > 0.001));
const within = (all, from, to) => all.reduce((sum, [a, b]) => sum + Math.max(0, Math.min(b, to) - Math.max(a, from)), 0);
const unknown = (cuts) => cuts.some((c) => !knows(c));
const knows = (cut) => within(heard, cut.cut_out, cut.cut_in) > (cut.cut_in - cut.cut_out) * 0.9;

// How much of a stretch was heard, leaving out what is cut from it.
function share(from, to) {
  const gone = parts().filter(isOut).map((p) => [p.cut_out, p.cut_in]);
  const stays = gone.reduce((all, [a, b]) => without(all, a, b), [[from, to]]);
  const all = stays.reduce((sum, [a, b]) => sum + b - a, 0);
  const have = stays.reduce((sum, [a, b]) => sum + within(heard, a, b), 0);
  return all < 0.05 || have > all - 0.3 ? 1 : have / all;
}

function hear(from, to) {
  if (to <= from) return;
  heard = joined([...heard, [from, to]]);
  const last = fresh.at(-1);
  if (last && from <= last.to + 0.05 && from >= last.from) last.to = Math.max(last.to, to);
  else fresh.push({ from, to, heard: true });
}
async function keep() {
  const all = fresh;
  fresh = [];
  if (all.length) await attempt(() => ask("listen", all));
}
const saving = setInterval(() => root && keep(), 5000);
saving.unref?.();

// Marks a stretch as heard, or as not heard.
function claim(from, to, yes) {
  if (yes) hear(from, to);
  else {
    heard = without(heard, from, to);
    fresh.push({ from, to, heard: false });
  }
  keep();
  tell();
}

// Shows what was heard: beside the paragraphs, on the whole episode, and how much is left.
function tell() {
  if (!root) return;
  shownAt = performance.now();
  text.heard(share);
  const all = project().length;
  const gone = parts().filter(isOut).reduce((sum, p) => sum + p.cut_in - p.cut_out, 0);
  const have = heard.reduce((sum, [a, b]) => sum + b - a, 0) - parts().filter(isOut).reduce((sum, p) => sum + within(heard, p.cut_out, p.cut_in), 0);
  const left = Math.max(0, all - gone - have);
  const cuts = twice().length;
  $("left").textContent = left >= 1 ? `${length(left)} unheard` : cuts ? `${cuts} cut${cuts === 1 ? "" : "s"} unheard` : "All heard";
  $("unheard").disabled = left < 1 && !cuts;
  editor.redrawOver();
}
export const listened = () => (root ? heard : []);

// ---- playing

let pos = 0; // the moment where it goes on from
let through = false; // whether it goes on through the episode, or only a stretch is played
let going = null; // the cuts that it goes on with
let exact = null; // the very spot that was clicked on the tracks, and on whose: {t, on}
let doing = null; // what is heard now: the kind of a stretch,
let redo = null; // where a pair of before and after starts over, if it was left during the first
let heardNow = null; // and the stretch itself
let from = null; // the last moment that was shown: {seg, t}
let placed = false; // whether the person put the cursor somewhere since

const playing = () => listen.playing();
export const head = () => (root && (playing() || pos) ? (from && playing() ? from.t : pos) : null);

export function quiet() {
  if (!root) return;
  listen.stop();
  [through, going, from] = [false, null, null];
  text.now(null);
  strip.at(pos, false);
  latest();
  sounds(null);
  keep();
  tell();
}

// Before something is undone: a single cut stops, and going through the episode goes on.
export const settle = () => through || quiet();

// Space: stops it, or goes on from where the cursor was put or else from where it was.
function toggle() {
  if (playing()) {
    const went = through;
    quiet();
    if (went && !placed) text.follow(pos);
    return;
  }
  const chosen = text.selection();
  if (chosen) return again(chosen);
  goOn(placed ? (text.cursor() ?? pos) : where());
}

// Where it goes on by itself. A before without its after was no use, so that starts over.
const where = () => {
  if (redo !== null) tip("over");
  return redo ?? pos;
};

function goOn(t) {
  if (t >= project().length - 0.1) t = 0;
  [through, placed, from, exact, redo] = [true, false, null, null, null];
  pos = land(made(), Math.max(0, t));
  going = cutNow();
  text.hold(false);
  strip.show(pos);
  listen.play(route(pos, unknown), moment, quiet);
  sounds("run");
}

// Plays some stretches by themselves. If it was going through the episode, it goes on after that.
function aloud(all) {
  from = null;
  going = null;
  const before = through;
  const list = all.filter((s) => s.to > s.from);
  sounds(list[0].kind, list[0]);
  text.hold(false);
  strip.cover(list[0].from, list.at(-1).to);
  listen.play(list[Symbol.iterator](), moment, () => (before ? goOn(where()) : quiet()));
}

// Some words at normal speed.
const again = ({ from, to }) => aloud([stretch(Math.max(0, from - 0.1), Math.min(project().length, to + 0.1), "words")]);

// The last few seconds at normal speed, and on from there.
function repeat() {
  if (!through) return goOn(back(made(), pos, LAST));
  const t = pos;
  aloud([stretch(back(made(), t, LAST), t, "again")]);
}

const heardOf = (seg, a, b) => seg.kind !== "before" && hear(a, b);

// Shows where the sound is, at `t` in the recording.
function moment(t, seg) {
  // Up to here it was heard, and what was left out on the way is known to be gone. As recorded is
  // only half of it: a cut counts once it was heard as it will be.
  if (from?.seg === seg) heardOf(seg, from.t, t);
  else {
    if (from) heardOf(from.seg, from.t, from.seg.to);
    heardOf(seg, seg.from, t);
  }
  from = { seg, t };
  if (going !== null) {
    pos = t;
    redo = seg.kind === "before" ? seg.from : null;
  }
  if (doing !== seg.kind || heardNow?.about !== seg.about) sounds(seg.kind, seg);
  text.now(t);
  if (going !== null && !placed) text.follow(t);
  strip.at(t, true);
  near();
  latest();
  announce();
  editor.at(t);
  const part = cur();
  // Half a minute of a long one is enough to know what it is.
  if (part && seg.kind !== "after" && !part.heard && t < part.cut_in && t > Math.min(part.cut_in - 0.3, part.cut_out + 30))
    known(part);
  if (performance.now() - shownAt > 400) tell();
  // One that it comes to is the one that the buttons are about.
  if (going === null || placed) return;
  const here = opened().find((p) => t > p.cut_out && t < p.cut_in);
  if (here && here.id !== at) {
    at = here.id;
    render();
  }
}

async function known(part) {
  part.heard = true;
  $("new").hidden = true;
  await attempt(() => ask("heard", part.id));
}

// What a cut sounds like: as recorded, or with it gone. Of a long one, its start and its end are
// enough to answer by.
function before(cut) {
  const all = alone(cut, "before");
  if (cut.cut_in - cut.cut_out <= LONG) return [all];
  const said = parts().find((p) => p.id === cut.part)?.said[1] ?? cut.cut_in;
  const last = Math.min(said + 0.5, cut.cut_in);
  let pieces = [
    [all.from, cut.cut_out + START],
    [Math.max(cut.cut_out + START, last - END), last],
    [Math.max(last, cut.cut_in - 1), all.to],
  ];
  // Without a long silence after what is said last, the last two are one.
  if (cut.cut_in - last < 2) pieces.splice(1, 2, [pieces[1][0], all.to]);
  return pieces.map(([a, b], i) => ({
    ...all,
    from: a,
    to: b,
    cuts: all.cuts.filter((c) => reach(c)[0] >= a && reach(c)[1] <= b),
    pause: i ? 0.25 : 0,
  }));
}

// The cut that is meant: the part on screen, or the one that the cursor is in.
function meant() {
  const part = cur();
  if (part) return { cut_out: part.cut_out, cut_in: part.cut_in, fade: part.fade, longer: part.longer, part: part.id };
  const word = text.selection() || text.word();
  if (!word) return null;
  if (word.cuts.length) return made().find((c) => c.id === word.cuts[0]);
  return made().find((c) => c.part !== undefined && c.cut_out < word.to && c.cut_in > word.from) || null;
}

function play() {
  const cut = meant();
  if (cut) aloud([...before(cut), { ...alone(cut, "after"), pause: 0.25 }]);
}

// Only one of the two. Doing it again stops it.
function only(which) {
  // One that comes up on the way as recorded: straight on to how it is cut.
  if (which === "after" && going !== null && doing === "before") {
    [pos, redo] = [heardNow.to, null];
    return aloud([{ ...heardNow, kind: "after", cuts: heardNow.about, pause: 0 }]);
  }
  const cut = meant();
  if (!cut) return;
  if (playing() && doing === which && going === null) return through ? goOn(where()) : quiet();
  aloud(which === "before" ? before(cut) : [alone(cut, "after")]);
}

// After something was changed, what that comes to is heard once.
const result = () => state.preferences.play_after_drag && meant() && only("after");

// The stretches that were not heard, leaving out what is cut and what is too short to matter.
function unheard() {
  const gone = made().filter((c) => !c.quiet).reduce((left, c) => without(left, c.cut_out, c.cut_in), [[0, project().length]]);
  const stays = heard.reduce((some, [a, b]) => without(some, a, b), gone).filter(([a, b]) => b - a > 1);
  // Also what leads up to a cut that nobody approved or heard.
  const cuts = twice().map(({ starts, to }) => [starts, to + 0.5]);
  return joined([...stays, ...cuts]);
}

// Plays on from the first moment that was not heard, or from the next one if it is there already.
function resume() {
  const all = unheard();
  const now = all.findIndex(([a, b]) => pos >= a - 0.1 && pos < b);
  const to = now === 0 && playing() ? (all[1] ?? all[0]) : all[0];
  if (!to) return;
  if (project().cuts.some((c) => c.auto)) tip("auto");
  text.visit(to[0]);
  aim(to[0], to[0]);
  goOn(to[0]);
}

const named = (track) => project().tracks[track]?.name ?? null;

// Goes to a moment, and plays on from there if it was playing.
export function seek(t, track) {
  if (!root) return;
  text.visit(t);
  aim(t, t);
  if (playing()) return goOn(t);
  exact = { t, on: named(track) };
  if (exact.on) tip("spot");
  [pos, placed, redo] = [t, false, null];
  strip.at(t, false);
  strip.show(t);
  editor.at(t);
  tell();
}

// ---- the tracks and the text go together: what the tracks show is shaded in the text, and is
// always in view there. Either one follows the other only when that would not be so.

const near = () => ($("back").hidden = !strip.away());

// The tracks show another stretch.
function turned(from, to, hand) {
  if (hand) text.hold(strip.away());
  if (hand && playing() && strip.away()) tip("away");
  text.stretch(from, to, hand);
  near();
  editor.redrawOver();
}

// The person scrolled the text.
function scrolled() {
  const t = text.elsewhere();
  if (t !== null) strip.look(t);
}

// Back to where it plays, or where it would go on.
function home() {
  text.hold(false);
  strip.show(playing() ? from.t : pos);
  const { from: a, to: b } = strip.view();
  text.stretch(a, b, true);
  near();
}
export const seen = () => (root ? strip.view() : null);

function faster(speed) {
  if (!Number.isFinite(speed)) speed = listen.speed;
  speed = Math.round(Math.max(SLOWEST, Math.min(FASTEST, speed)) * 100) / 100;
  const other = speed !== listen.speed;
  listen.setSpeed(speed);
  for (const node of $("speeds").querySelectorAll("button")) node.setAttribute("aria-pressed", String(+node.dataset.speed === speed));
  $("speed").value = speed;
  if (other && going !== null) goOn(where());
}

// Says on the buttons what is heard.
function sounds(kind, seg) {
  doing = kind;
  heardNow = seg;
  if (!root) return;
  // Which of the two is heard is on the tracks, and what is heard is not struck out.
  text.recorded(kind === "before" ? seg.about : []);
  announce();
  strip.draw();
  for (const which of ["before", "after"]) $(which).setAttribute("aria-pressed", String(kind === which));
  $("again").firstChild.textContent = kind ? "Pause" : text.selection() ? "Play these" : "Play";
}

// Says which of the two is heard, and a little ahead that a cut will be heard both ways.
const SOON = 3; // seconds ahead
function announce() {
  const fast = listen.speed > 1;
  if (going !== null) {
    if (doing === "before") tip(heardNow.about.length > 1 ? "close" : "twice");
    if (fast && ["before", "edit"].includes(doing)) tip("slow");
  }
  let [kind, says] = ["", ""];
  if (doing === "before") [kind, says] = [doing, "Before: as recorded"];
  else if (doing === "after") [kind, says] = [doing, "After: with it cut"];
  else if (doing === "edit" && fast) [kind, says] = ["soon", "At 1x around a cut"];
  else if (doing === "run" && going !== null) {
    const next = nextCuts().find(({ starts, from }) => pos < from && starts - pos < SOON * Math.max(1, listen.speed));
    if (next?.twice) [kind, says] = ["soon", "Next: a new cut, before and after"];
    else if (next && fast) [kind, says] = ["soon", "Next: a cut, at 1x"];
  }
  // The speed that was picked waits meanwhile.
  $("speeds").classList.toggle("slow", fast && ["before", "after", "edit", "words", "again"].includes(doing));
  if ($("which").textContent === says) return;
  $("which").dataset.kind = kind;
  $("which").textContent = says;
}

// The cuts that it comes to, and the ones of them that will be heard both ways. They are looked up
// again when the cuts or what was heard are others.
let looked = { of: null, by: null, all: [] };
function nextCuts() {
  if (looked.of !== project() || looked.by !== heard) looked = { of: project(), by: heard, all: listen.ahead(unknown) };
  return looked.all;
}
const twice = () => nextCuts().filter((c) => c.twice);

// ---- what is on the tracks

// What stands over the cuts.
function tags() {
  const now = heardNow?.about?.[0];
  const all = twice().map((c) => ({ ...c, text: "Before + after" }));
  if (!now || (doing !== "before" && doing !== "after")) return all;
  const [from, to] = [now.cut_out, Math.max(...heardNow.about.map((c) => c.cut_in))];
  return [...all.filter((c) => c.to < from || c.from > to), { from, to, kind: doing, text: doing === "before" ? "Before" : "After" }];
}

// Everything that is cut or may be, for the tracks.
function cuts() {
  const same = (c) => (one) => one.id === c.id && one.part === c.part;
  const back = doing === "before" ? heardNow.about : [];
  const all = made().map((c) => ({ ...c, on: !back.some(same(c)), now: c.part !== undefined && c.part === at }));
  const open = opened().map(({ id, cut_out, cut_in, fade, longer }) => ({ cut_out, cut_in, fade, longer, part: id, on: false, now: id === at }));
  return [...all, ...open];
}

// An edge was dragged on the tracks.
function shaped(cut) {
  const { id, part, cut_out, cut_in, fade, longer = [0, 0] } = cut;
  const c = id === undefined ? null : project().cuts.find((one) => one.id === id);
  return once(async () => {
    const same = c && { own: cut.own, quiet: c.quiet };
    const done = await (c ? change("adjust", { id, cut_out, cut_in, fade, longer, ...same }) : change("shape_part", [part, cut_out, cut_in, fade, longer]));
    if (!done || !root) return strip.draw();
    if (part !== undefined) at = part;
    // It is another cut now, and playing it below is hearing it.
    const [a, b] = reach(cut);
    claim(Math.max(0, a - 1), Math.min(project().length, b + 1), false);
    if (!state.preferences.play_after_drag) tip("changed");
    await changed();
    if (state.preferences.play_after_drag) aloud([alone(made().find((m) => m.id === id && m.part === part) || meant(), "after")]);
  });
}

// ---- the words

// Shows what has become of it without moving the words, and before it is played on.
async function changed() {
  staying = true;
  await update();
  staying = false;
}
let staying = false;

function onWords(choice, chosen = text.selection() || text.word()) {
  if (!chosen) return;
  const { from, to, cuts } = chosen;
  const keep = choice === "keep";
  if (keep ? !chosen.goes : !chosen.stays) return text.collapse();
  return once(async () => {
    if (!root) return;
    const done = keep
      ? await change("keep_words", { from, to, cuts })
      : await change("cut_words", { from, to, choice, part: at });
    if (!done || !root) return;
    text.collapse();
    placed = false;
    if (!through) pos = from;
    const went = parts().find((p) => p.cut_out < to && p.cut_in > from && isOut(p));
    if (!keep && went) [at, aside] = [went.id, false];
    await changed();
    const near = cur() && cur().cut_out < to + 2 && cur().cut_in > from - 2;
    if (near && cur().choice !== "keep") result();
  });
}

// Puts an edge where what is said from `a` to `b` is the first or the last thing to go.
function drop(edge, a, b) {
  const [first, last] = cur().said;
  const span = edge === "cut_out" ? [a, Math.max(last, b, a + 0.1)] : [Math.min(first, a, b - 0.1), b];
  return here(async () => {
    const done = await change("part", { part: { there: at }, from: span[0], to: span[1] });
    if (!done) return text.shift({ cut_out: cur().cut_out, cut_in: cur().cut_in });
    await changed();
    result();
  });
}

// The person went to what is said from `a` to `b`: the part that is there is the one on screen, and
// if there is none, no other one is answered by mistake.
function aim(a, b) {
  const part = parts().find((p) => p.choice !== "keep" && p.cut_out <= b && p.cut_in >= a);
  if (part && part.id === at) return;
  [at, aside] = [part?.id ?? null, !part];
  shown = part ? key_(part) : null;
  render();
}

function moved() {
  [placed, exact] = [true, null];
  const word = text.selection() || text.word();
  if (!word) return;
  aim(word.from + 0.01, word.to - 0.01);
  if (!playing()) {
    strip.at(text.cursor(), false);
    strip.show(text.cursor());
    editor.at(text.cursor());
  } else strip.draw();
  offers();
  latest();
}

// The mouse selects on the tracks.
function select(a, b, done) {
  text.choose(a, b);
  if (done) moved();
  else strip.draw();
}

// What a right click offers.
function menu() {
  const some = text.selection();
  const word = some || text.word();
  const cut = meant();
  const near = (t) => (exact ? Math.abs(t - exact.t) < 0.1 : t > word.from - 0.05 && t < word.to + 0.05);
  const flag = project().notes.find(([t]) => near(t));
  const known = share(word.from, word.to) === 1;
  return [
    { text: "Cut", hint: "Del", off: !word.stays, does: () => onWords("cut", word) },
    { text: "Cut and save as outtake", off: !word.stays, does: () => onWords("outtake", word) },
    { text: "Put back", off: !word.goes, does: () => onWords("keep", word) },
    null,
    { text: "Play from here", does: () => goOn(some ? some.from : spotted()) },
    { text: "Play this at 1x", does: () => again(word) },
    ...(cut ? [{ text: "Play as recorded", hint: "1", does: () => only("before") }, { text: "Play with it cut", hint: "2", does: () => only("after") }] : []),
    null,
    flag
      ? { text: "Remove the marker", does: () => unflag(flag[0]) }
      : { text: "Add a marker", does: () => plant(some ? some.from : spotted()) },
    { text: known ? "Mark as not heard" : "Mark as heard", does: () => claim(word.from, word.to, !known) },
    null,
    { text: "Copy text", hint: "Ctrl+C", does: () => navigator.clipboard?.writeText(word.text).catch(() => {}) },
  ];
}

// The buttons are about the words while some are selected.
function offers() {
  if (!root) return;
  const some = text.selection();
  const word = some || (at === null && text.word());
  const back = some || cur()?.choice !== "open";
  $("rej").firstChild.textContent = back ? "Put back" : "Keep";
  $("rej").disabled = !(cur() || word?.goes);
  $("acc").firstChild.textContent = some ? "Cut words" : "Cut";
  $("out").firstChild.textContent = "Outtake";
  for (const id of ["out", "acc"]) $(id).disabled = !(some || cur());
  for (const id of ["before", "after", "both"]) $(id).disabled = !meant();
  if (!playing()) sounds(null);
}

// ---- markers

const plant = (t) =>
  once(async () => {
    if (!root || !(await change("flag", { at: t, text: ahead.trim(), on: exact?.on }))) return;
    used();
    await changed();
  });
const unflag = (t) =>
  once(async () => {
    if (root && (await change("flag", { at: t, text: null }))) await changed();
  });
const noteAt = (t) => project().notes.find(([at]) => Math.abs(at - t) < 0.02);

// The note that was written ahead is on a marker now.
function used() {
  ahead = "";
  if (root) $("ahead").value = "";
}

// Where a marker would go: where the tracks were clicked, or the cursor was put, or where it is.
const spotted = () => exact?.t ?? (placed ? (text.cursor() ?? pos) : pos);

// The part that a marker would go on, if it is about that one.
function subject(t) {
  const part = !exact && cur();
  return part && !(going !== null && !placed && (t < part.cut_out - 1 || t > part.cut_in + 1)) ? part : null;
}

// A marker on the part on screen, or if there is none, where it plays or the cursor is.
function mark() {
  const t = spotted();
  if (subject(t))
    return here(async (part) => {
      const puts = part.marker === null;
      if (!(await change("mark_part", [part.id, puts ? ahead.trim() : null]))) return;
      if (puts) used();
      await changed();
    });
  const there = noteAt(t);
  return there ? unflag(there[0]) : plant(t);
}

// The last marker up to where it plays, whichever tab it was put down in: {t, text, call, id}.
function last() {
  const t = spotted();
  const part = subject(t);
  const all = [
    ...project().notes.map(([at, text, on]) => ({ t: at, text, on, call: "flag", id: at })),
    ...parts().map((p) => ({ t: p === part ? Math.min(p.cut_out, t) : p.cut_out, at: p.cut_out, text: p.marker, call: "mark_part", id: p.id })),
    ...project().cuts.map((c) => ({ t: c.cut.cut_out, text: c.marker, call: "mark", id: c.id })),
  ];
  return all.filter((m) => m.text !== null && m.t <= t + 0.02).reduce((best, m) => (best && best.t > m.t ? best : m), null);
}

// Shows the note on the last marker, unless one is being written.
function latest() {
  if (!root || held || document.activeElement === $("note")) return;
  const marker = last();
  $("when").textContent = marker ? [clock(marker.at ?? marker.t), marker.on].filter(Boolean).join(" ") : "";
  $("note").disabled = !marker;
  $("note").value = marker?.text ?? "";
  const part = subject(spotted());
  $("mark").setAttribute("aria-pressed", String(part ? part.marker !== null : Boolean(noteAt(spotted()))));
}

const note = (marker, words) =>
  once(async () => {
    if (!root || !marker) return;
    const { call, id } = marker;
    const input = call === "flag" ? { at: id, text: words } : call === "mark" ? { id, marker: words } : [id, words];
    if (await change(call, input)) await changed();
  });

// ---- answering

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
    if (!(await change("choose", [part.id, choice]))) return;
    // While it goes through the episode, that goes on. Otherwise the next one comes up.
    if (through) {
      await changed();
      if (choice !== "keep") result();
      return;
    }
    quiet();
    next();
    if (at === null) [pos, placed, aside] = [part.cut_in, false, true];
    await update(true);
  });

function reply(choice) {
  if (text.selection()) return onWords(choice);
  if (at !== null) return answer(choice);
  if (choice === "keep") return onWords(choice);
}

function go(by) {
  const now = cur()?.cut_out ?? pos;
  const to = by > 0 ? parts().find((p) => p.cut_out > now) : parts().findLast((p) => p.cut_out < now);
  if (!to) return;
  pick(to.id);
  [exact, redo] = [null, null];
  quiet();
  update(true);
}

// On to what is left once every part is answered.
const onward = () => {
  const open = project().cuts.filter((c) => stateOf(c) === "open").map(tabOf);
  return open.length ? editor.go(open.includes("cuts") ? "cuts" : "sounds", undefined, true) : editor.go("write");
};

// ---- putting it on the page

const length = (s) => (s < 60 ? `${s.toFixed(0)} s` : `${Math.floor(s / 60)} min ${Math.floor(s % 60)} s`);
const WHY = {
  before: (why) => `The show seems to start with "${why}"`,
  after: (why) => `The show seems to end with "${why}"`,
  retake: (why) => `"${why}" is said again right after`,
  talk: (why) => `Someone says "${why}"`,
};
const DONE = { keep: "Kept.", cut: "Cut.", outtake: "Cut and saved as an outtake." };
const sentence = (text) => text.charAt(0).toUpperCase() + text.slice(1).replace(/\.$/, "");
const key_ = (part) => [part.id, part.cut_out, part.cut_in].join(" ");

export async function render(autoplay) {
  if (!root) return;
  // The last one may not be suggested any more, or a new one may have come.
  if (!cur()) at = aside ? null : ((opened().find((p) => p.cut_out >= spot) || opened()[0])?.id ?? null);
  const part = cur();
  const count = (...choices) => parts().filter((p) => choices.includes(p.choice)).length;
  const tally = parts().length ? `${count("cut", "outtake")} cut, ${count("keep")} kept, ${count("open")} to go` : "";
  $("about").hidden = !part;
  $("answered").hidden = Boolean(part);
  latest();
  showLost();
  await filling;
  if (!root || cur() !== part) return;
  // What plays on goes by the cuts as they are now.
  if (going !== null && going !== cutNow()) goOn(where());
  text.draw(part, staying || shown === (part && key_(part)));
  text.flag(project().notes);
  if (part) about(part, tally);
  else {
    editor.where("", tally);
    finished();
  }
  offers();
  tell();
  const now = part && key_(part);
  const other = now !== shown;
  shown = now;
  if (part && other && !staying && going === null) {
    spot = part.cut_out;
    text.show();
    strip.show(part.cut_out, part.cut_in);
    if (!playing()) {
      [pos, placed] = [Math.max(0, part.cut_out - 1), false];
      strip.at(pos, false);
    }
  } else strip.draw();
  if (!playing()) editor.at(pos);
  if (autoplay && part && !through) play();
}

function about(part, tally) {
  const place = parts().indexOf(part) + 1;
  editor.where(`Part ${place} of ${parts().length}: ${part.title}, ${length(part.cut_in - part.cut_out)}`, tally);
  const why = part.quoted ? WHY[part.kind](part.why) : sentence(part.why) || (part.kind === "picked" ? "Your own selection" : "Set by you");
  $("reason").textContent = `${why}. ${DONE[part.choice] ? DONE[part.choice] : ""}`;
  $("new").hidden = part.heard || part.kind === "picked";
  for (const [id, choice] of [["rej", "keep"], ["out", "outtake"], ["acc", "cut"]])
    $(id).setAttribute("aria-pressed", String(part.choice === choice));
}

// ---- cuts that an earlier version may have undone (L12)

let lostAt = 0;

function showLost(by = 0) {
  const all = project().lost;
  $("lost").hidden = !all.length;
  if (!all.length) return;
  lostAt = (lostAt + by + all.length) % all.length;
  const { from, kind } = all[lostAt];
  $("lostone").textContent = `Lost cut? ${kind === "um" ? "Um" : "Pause"} at ${clock(from)} (${lostAt + 1} of ${all.length})`;
  $("lostnext").hidden = $("lostall").hidden = all.length < 2;
  if (by) hearLost();
}

// As it is now, with it left in.
function hearLost() {
  const { from, to } = project().lost[lostAt];
  again({ from: from - 1.5, to: to + 1.5 });
}

const answerLost = (go, ids) =>
  once(async () => {
    const all = ids || [project().lost[lostAt].id];
    if (!(await change("settle", [all, go])) || !root) return;
    await changed();
  });

// No part is on screen: how many there are to go, or what to do after that.
function finished() {
  for (const id of ["rej", "out", "acc"]) $(id).removeAttribute("aria-pressed");
  const open = opened().length;
  const small = { class: "b small" };
  const left = project().cuts.some((c) => stateOf(c) === "open");
  $("answered").replaceChildren(
    el("p", {}, open ? `${open} longer part${open > 1 ? "s" : ""} to go.` : parts().length ? "All longer parts answered." : "No longer parts suggested."),
    ...(open
      ? [button("Show the next one", () => (cur() || go(1), at === null && go(-1)), small)]
      : [button(left ? "Go on to the cuts" : "Go on to write the edit", onward, { ...small, id: "onward" })]),
  );
}

function build() {
  const small = (id, text, hint, act, more) => {
    const node = button(text, act, { id, class: "b small", ...more });
    if (hint) node.append(" ", el("small", {}, hint));
    return node;
  };
  return el(
    "div",
    { id: "parts" },
    el(
      "main",
      { id: "one", class: "panel" },
      el(
        "div",
        { class: "row", id: "topic" },
        el("div", { class: "row", id: "about" }, el("p", { id: "reason" }), el("span", { id: "new", class: "badge" }, "Unheard")),
        el("section", { id: "answered", class: "row", hidden: true }),
        el("p", { id: "which", role: "status", "data-kind": "" }),
      ),
      el(
        "div",
        { class: "row", id: "lost", hidden: true },
        el("span", { id: "lostone", title: "Cutting a word next to it may have put it back." }),
        el("span", { class: "gap" }),
        small("losthear", "Listen", null, hearLost),
        small("lostnext", "Next", null, () => showLost(1)),
        small("lostkeep", "Leave in", null, () => answerLost(false)),
        small("lostcut", "Cut", null, () => answerLost(true)),
        small("lostall", "Cut all", null, () => answerLost(true, project().lost.map((c) => c.id))),
      ),
      el(
        "div",
        { id: "tracks" },
        el("canvas", {
          id: "strip",
          role: "img",
          "aria-label": "The tracks around where it plays, with every cut. Drag the edges of a cut, or click to go there.",
        }),
        small("back", "Back to playhead", "F", home, { hidden: true }),
      ),
      el(
        "div",
        { class: "row", id: "tools" },
        small("before", "As recorded", "1", () => only("before")),
        small("after", "With it cut", "2", () => only("after")),
        small("both", "Both", "3", play),
        el("span", { class: "gap" }),
        el("span", { class: "soft", id: "left" }),
        small("unheard", "First unheard", "J", resume, { title: "Goes to where you left off. Again: on to the next unheard part." }),
        el(
          "div",
          { id: "speeds", role: "group", "aria-label": "Speed", title: "Playback speed ([ and ]). Cuts always play at 1x." },
          ...SPEEDS.map((speed) =>
            button(`${speed}x`, () => faster(speed), { class: "b small", "data-speed": speed, "aria-pressed": String(speed === listen.speed) }),
          ),
          el("input", {
            id: "speed",
            type: "number",
            min: SLOWEST,
            max: FASTEST,
            step: 0.05,
            title: `Any speed from ${SLOWEST}x to ${FASTEST}x`,
            "aria-label": "Speed",
            onchange: (e) => faster(e.target.valueAsNumber),
            onkeydown: (e) => e.key === "Enter" && e.target.blur(),
          }),
        ),
      ),
      el(
        "div",
        { class: "row", id: "notes" },
        el("label", { for: "note" }, "Last marker ", el("span", { id: "when" }), el("small", {}, "E")),
        el("input", {
          id: "note",
          type: "text",
          placeholder: "Note",
          onfocus: () => (held = last()),
          onchange: (e) => note(held, e.target.value.trim()),
          onblur: () =>
            once(() => {
              held = null;
              latest();
            }),
          onkeydown: (e) => e.key === "Enter" && e.target.blur(),
        }),
        el("label", { for: "ahead" }, "Next marker"),
        el("input", {
          id: "ahead",
          type: "text",
          placeholder: "Note to put on it",
          value: ahead,
          oninput: (e) => (ahead = e.target.value),
          onkeydown: (e) => e.key === "Enter" && e.target.blur(),
        }),
      ),
      el("div", { id: "words", role: "group", tabindex: 0, "aria-label": "The transcript" }),
    ),
  );
}

const controls = () =>
  el(
    "div",
    { id: "bar", class: "panel three" },
    key("again", "Play", "Space", toggle),
    key("repeat", `Last ${LAST} s again`, "L", repeat, { title: "At 1x" }),
    key("mark", "Marker", "M", mark, { "aria-pressed": "false" }),
    key("prev", "Previous part", "P", () => go(-1)),
    key("skip", "Next part", "N", () => go(1)),
    el("span", { class: "gap" }),
    key("rej", "Keep", "R", () => reply("keep"), { class: "b no" }),
    key("out", "Outtake", "O", () => reply("outtake"), { title: "Cut it and save it as an outtake" }),
    key("acc", "Cut", "Enter", () => reply("cut"), { class: "b go" }),
  );

const KEYS = {
  enter: () => reply("cut"),
  r: () => reply("keep"),
  o: () => reply("outtake"),
  m: mark,
  e: () => $("note").focus(),
  " ": toggle,
  l: repeat,
  j: resume,
  f: home,
  p: () => go(-1),
  n: () => go(1),
  1: () => only("before"),
  2: () => only("after"),
  3: play,
  "[": () => faster(listen.speed - 0.25),
  "]": () => faster(listen.speed + 0.25),
};
addEventListener("keydown", (e) => root && !text.press(e) && editor.press(e, KEYS));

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
  finds = { before: pointOut("before", "Set show start"), after: pointOut("after", "Set show end") };

  // The language model is only a second way to find what the list above has.
  const field = (name, text, type = "text", more = {}) => [
    el("label", { for: `helper-${name}` }, text),
    el("input", {
      id: `helper-${name}`,
      type,
      value: state.preferences.helper[name],
      autocomplete: "off",
      spellcheck: false,
      onchange: (e) => set(name, e.target.value.trim()),
      ...more,
    }),
  ];
  const set = async (name, value) => {
    const helper = { ...state.preferences.helper, [name]: value };
    const kept = await attempt(() => ask("preferences", { ...state.preferences, helper }));
    if (kept) state.preferences = kept;
  };
  const look = async (e) => {
    e.preventDefault();
    quiet();
    for (const name of ["url", "model", "key"]) await set(name, e.target.querySelector(`#helper-${name}`).value.trim());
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
      el("summary", {}, "Language model"),
      el("p", { class: "soft" }, "Suggests more parts to cut. Sends the transcript, not the audio."),
      el(
        "form",
        { onsubmit: look },
        ...field("url", "Server", "text", { title: "Any OpenAI-compatible server. The default is Ollama on this computer." }),
        ...field("model", "Model"),
        ...field("key", "API key", "password", { placeholder: "Optional" }),
        el("button", { type: "submit", class: "b small" }, "Get suggestions"),
      ),
    ),
  );
}

export function sync() {
  for (const [kind, node] of Object.entries(finds)) node.hidden = parts().some((p) => p.kind === kind);
}

// ---- the tab

let filling = null; // done once the words are there

export function start(bench, bottom) {
  const mine = (root = build());
  foot = bottom;
  bench.replaceChildren(root);
  foot.replaceChildren(controls());
  shown = null;
  placed = false;
  listen.setSpeed(1);
  faster(1);
  text.start($("words"), {
    cut: onWords,
    shift: (edge, t) => text.shift({ [edge]: t }),
    drop,
    back: () => cur() && text.shift({ cut_out: cur().cut_out, cut_in: cur().cut_in }),
    moved,
    menu,
    ear: (a, b) => claim(a, b, share(a, b) < 1),
    scrolled,
    point: strip.shine,
  });
  strip.start($("strip"), {
    cuts,
    tags,
    notes: () => project().notes,
    carry: (from, to) => once(async () => root && (await change("move_flag", [from, to])) && changed()),
    words: text.during,
    chosen: text.selection,
    go: seek,
    select,
    drop: shaped,
    point: text.shine,
    menu: (t, x, y, track) => {
      const some = text.selection();
      if (!some || t < some.from || t > some.to) {
        text.visit(t);
        moved();
        exact = { t, on: named(track) };
        if (!playing()) strip.at(t, false);
      }
      text.ask(t, x, y);
    },
    seen: turned,
  });
  filling = attempt(() => Promise.all([ask("around", { from: 0, to: project().length }), ask("listened")])).then((both) => {
    if (!both || root !== mine) return;
    listen.spoken(both[0].words);
    text.fill(both[0].words);
    heard = joined(both[1]);
    // It goes on where the person left off.
    if (!pos && at === null && !opened().length && unheard().length) {
      pos = unheard()[0][0];
      strip.at(pos, false);
      strip.show(pos);
      text.visit(pos);
    }
    const { from, to } = strip.view();
    text.stretch(from, to);
  });
  // A click leaves the keys to the text: Enter does not press this again.
  for (const node of [root, foot.firstElementChild]) node.addEventListener("click", (e) => e.detail && e.target.closest("button")?.blur());
}

export function stop() {
  quiet();
  text.stop();
  strip.stop();
  clear();
  root = null;
  foot = null;
}

export const look = () => root && strip.draw();
export const redraw = () => root && (strip.draw(), text.place());
export const place = () => at;
export function pick(id) {
  [at, aside, shown] = [id, false, null];
}
export function sees({ cut_out, cut_in }) {
  const { from, to } = strip.view();
  return cut_out < to && cut_in > from;
}

export function forget() {
  [at, aside, spot, pos, held, ahead, heard, fresh] = [null, false, 0, 0, null, "", [], []];
}
