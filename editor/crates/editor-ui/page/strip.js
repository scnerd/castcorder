// The tracks around where it plays. They hold still while the playhead moves over them, and turn to
// the next page when it gets to the edge. Any edge of a cut can be dragged (L10).
import { ask, attempt, state } from "/app.js";
import { drawStrip, stripAt } from "/draw.js";
import * as editor from "/editor.js";
import { fadesOut, fadeTo, on as onTrack, reach } from "/removal.js";

const NEAR = 10; // seconds that are shown
const EDGE = 0.97; // how far across the page it turns,
const START = 0.05; // and where the playhead is on the next one

let node = null;
// {cuts, notes, words, chosen, go, select, drop, point, menu, seen}
let act = {};
let first = 0; // the moment at the left edge
let wide = NEAR;
let fitted = false; // whether that was made to fit something
let head = 0; // where it plays, or would go on
let going = false; // whether it plays
let loose = false; // whether the person went elsewhere, so that the pages are not turned
let light = null; // what is pointed at in the words: {track, from, to}
let drag = null; // {cut, edge, moved} while an edge is dragged
let down = null; // what else the mouse does: {x, t, first, pans, moved}
let loading = null; // until what is shown has stayed the same for a moment
let tiles = new Map(); // what was loaded: {from, to, peaks, sounds}

const end = () => state.project.length;
const last = () => first + wide;
const inView = (t) => t >= first && t <= last();

export function start(canvas, doing) {
  node = canvas;
  act = doing;
  [first, wide, fitted, head, going, loose, light, drag, down] = [0, NEAR, false, 0, false, false, null, null, null];
  tiles = new Map();
  listen();
}
export function stop() {
  node = null;
  tiles = new Map();
}

// Loads what is on screen and what comes next, in stretches that are the same wherever the tracks
// are.
function load() {
  const long = [20, 80, 320, 1280, 5120].find((l) => l >= wide * 1.5) || 5120;
  const steps = 2000;
  const some = [];
  for (let i = Math.floor(first / long); i <= Math.floor(Math.min(end() - 0.01, first + wide * 2) / long); i++) {
    const key = `${long} ${i} ${state.preferences.sound === "wave"}`;
    // Places that are only passed are not worth loading.
    if (!tiles.has(key) && !loading) {
      const [a, b] = [i * long, Math.min(end(), (i + 1) * long)];
      const tile = { from: a, to: b, peaks: null, sounds: new Map() };
      tiles.set(key, tile);
      attempt(() => ask("overview", { steps, from: a, to: b })).then((peaks) => {
        tile.peaks = peaks;
        draw();
      });
      attempt(() => editor.sounds(a, b, steps)).then((sounds) => {
        if (sounds) tile.sounds = sounds;
        draw();
      });
      if (tiles.size > 12) tiles.delete(tiles.keys().next().value);
    }
    if (tiles.has(key)) some.push(tiles.get(key));
  }
  return some;
}

export function draw() {
  if (!node) return;
  const cuts = act.cuts().map((c) => (drag && same(c, drag.cut) ? drag.cut : c));
  const room = matchMedia(editor.FIT).matches ? node.closest("main").clientHeight * 0.36 : 0;
  drawStrip(node, {
    tiles: load(),
    tracks: editor.tracks(),
    mode: state.preferences.sound,
    from: first,
    to: last(),
    head,
    playing: going,
    cuts,
    notes: act.notes().map((n) => (carried && n[0] === carried.from ? [carried.to, ...n.slice(1)] : n)),
    words: act.words(first, last()),
    chosen: act.chosen(),
    light,
    tags: act.tags(),
    room,
  });
}

// Shows another page. `hand` says whether the person asked for just that.
function turn(to, hand = false) {
  first = Math.max(0, Math.min(end() - wide * 0.3, to));
  if (hand) {
    clearTimeout(loading);
    loading = setTimeout(() => {
      loading = null;
      draw();
    }, 80);
    loose = !inView(head);
  }
  act.seen(first, last(), hand);
  draw();
}

let carried = null; // a marker that is dragged: {from, to}

// It plays at this moment, or would go on from there.
export function at(t, plays) {
  [head, going] = [t, plays];
  if (inView(t)) loose = false;
  // Nothing moves under the mouse while it is held down.
  const turns = plays && !loose && !drag && !down && !carried && !(t >= first && t <= first + wide * EDGE) && last() < end();
  if (turns) turn(t - wide * START);
  else draw();
}
export const away = () => !inView(head);

// Shows this moment, and all until `to` if that is given. What is in view already stays put.
export function show(t, to = t) {
  loose = false;
  if (to > t) {
    wide = Math.max(NEAR, Math.min(end(), (to - t) * 1.4));
    fitted = true;
    return turn((t + to - wide) / 2);
  }
  if (fitted) [wide, fitted] = [NEAR, false];
  else if (inView(t)) return draw();
  turn(t - wide * 0.3);
}

// Shows a stretch whole if there is room, without going closer.
export function cover(from, to) {
  loose = false;
  if ((inView(from) && inView(to)) || to - from > wide) return;
  turn((from + to - wide) / 2);
}

// The text shows other words: so does this.
export function look(t) {
  turn(t, true);
}

export function shine(span) {
  light = span;
  draw();
}

// Makes one fade reach to `t`: on the one track if that has its own edges, or else on all. It stops
// short of the cuts beside it.
function faded({ cut, side, track }, t) {
  const name = editor.tracks().find((one) => one.index === track)?.name;
  const others = act.cuts().filter((c) => c.on && !same(c, cut));
  for (const other of others) {
    const [a, b] = reach(other);
    if (side && a > cut.cut_in) t = Math.min(t, a - 0.01);
    if (!side && b < cut.cut_out) t = Math.max(t, b + 0.01);
  }
  t = Math.max(0, Math.min(end(), t));
  const own = cut.own?.[name];
  const { fade, longer } = fadeTo(own ? onTrack(cut, name) : cut, side, t, cut.quiet ? cut.cut_in - cut.cut_out : Infinity);
  if (own) cut.own = { ...cut.own, [name]: { ...own, fade, longer } };
  else Object.assign(cut, { fade, longer });
}

const same = (a, b) => a.id === b.id && a.part === b.part;

// What is shown, for finding what is at a place in it.
export const view = () => ({ from: first, to: last(), cuts: act.cuts(), tracks: editor.tracks(), notes: act.notes() });

function listen() {
  const time = (e) => Math.max(0, Math.min(end(), stripAt(node, view(), e).t));
  node.addEventListener("pointerdown", (e) => {
    if (e.button > 1) return;
    e.preventDefault(); // the middle button would scroll by itself
    const on = stripAt(node, view(), e);
    if (!e.button && on.note) carried = { from: on.note[0], to: on.note[0] };
    else if (!e.button && on.cut && (on.edge || on.side >= 0)) drag = { ...on, cut: { ...on.cut }, moved: false };
    else down = { x: e.clientX, t: time(e), first, pans: e.button === 1, moved: false };
    node.setPointerCapture(e.pointerId);
  });
  node.addEventListener("pointermove", (e) => {
    const on = stripAt(node, view(), e);
    if (carried) {
      carried.to = time(e);
      return draw();
    }
    if (drag) {
      const { cut, edge, side } = drag;
      const least = cut.fade + 0.02;
      if (side >= 0) faded(drag, on.t);
      else if (edge === "cut_out") cut.cut_out = Math.max(cut.cut_out - fadesOut(cut)[0], Math.min(on.t, cut.cut_in - least));
      else cut.cut_in = Math.min(end(), Math.max(on.t, cut.cut_out + least));
      drag.moved = true;
      return draw();
    }
    if (down) {
      if (!down.moved && Math.abs(e.clientX - down.x) < 5) return;
      down.moved = true;
      if (!down.pans) return act.select(down.t, time(e));
      node.style.cursor = "grabbing";
      return turn(down.first - ((e.clientX - down.x) / node.clientWidth) * wide, true);
    }
    node.style.cursor = on.edge || on.note || on.side >= 0 ? "ew-resize" : "text";
    act.point(on);
  });
  node.addEventListener("pointerup", (e) => {
    const [was, how] = [drag, down];
    [drag, down] = [null, null];
    if (carried) {
      const { from, to } = carried;
      carried = null;
      return Math.abs(to - from) * (node.clientWidth / wide) > 3 ? act.carry(from, to) : act.go(from);
    }
    if (was) return was.moved ? act.drop(was.cut) : draw();
    if (!how) return;
    if (how.pans) node.style.cursor = "text";
    else if (how.moved) act.select(how.t, time(e), true);
    else act.go(time(e), stripAt(node, view(), e).track);
  });
  node.addEventListener("pointercancel", () => {
    [drag, down, carried] = [null, null, null];
    draw();
  });
  node.addEventListener("pointerleave", () => act.point(null));
  node.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    act.menu(time(e), e.clientX, e.clientY, stripAt(node, view(), e).track);
  });
  // The wheel moves along the tracks, and with Ctrl it shows more or less around the mouse.
  node.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const by = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
      if (!e.ctrlKey && !e.metaKey) return turn(first + (by / 800) * wide, true);
      const t = time(e);
      const share = (t - first) / wide;
      wide = Math.max(3, Math.min(end(), wide * 1.0015 ** by));
      fitted = false;
      turn(t - share * wide, true);
    },
    { passive: false },
  );
}
