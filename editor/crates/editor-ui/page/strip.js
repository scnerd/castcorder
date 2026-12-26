// The tracks around where it plays: they move along under it, with every cut where it falls. Any
// edge can be dragged (L10).
import { ask, attempt, state } from "/app.js";
import { drawStrip, stripAt } from "/draw.js";
import * as editor from "/editor.js";

const NEAR = 10; // seconds that are shown
const HEAD = 0.35; // where in them it plays

let node = null;
let act = {}; // {cuts, notes, go, drop}
let middle = 0; // the moment that is at the playhead
let wide = NEAR;
let fitted = false; // whether that was made to fit something
let head = null; // where it plays
let drag = null; // {cut, edge, moved} while one is dragged
let loading = null; // until what is shown has stayed the same for a moment
let tiles = new Map(); // what was loaded: {from, to, peaks, sounds}

const end = () => state.project.length;
const from = () => middle - wide * HEAD;

export function start(canvas, doing) {
  node = canvas;
  act = doing;
  [head, drag, wide] = [null, null, NEAR];
  tiles = new Map();
  listen();
}
export function stop() {
  node = null;
  tiles = new Map();
}

// Loads what is on screen and what comes next, in stretches that are the same however far the
// tracks have moved.
function load() {
  const long = [20, 80, 320, 1280, 5120].find((l) => l >= wide * 1.5) || 5120;
  const steps = 2000;
  const first = Math.max(0, Math.floor(from() / long));
  const last = Math.floor(Math.min(end() - 0.01, from() + wide * 1.5) / long);
  const some = [];
  for (let i = first; i <= last; i++) {
    const key = `${long} ${i} ${state.preferences.sound === "wave"}`;
    // Places that are only passed are not worth loading.
    if (!tiles.has(key) && !drag && !loading) {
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
  const room = matchMedia(editor.FIT).matches ? node.parentElement.clientHeight * 0.36 : 0;
  drawStrip(node, {
    tiles: load(),
    tracks: editor.tracks(),
    mode: state.preferences.sound,
    from: from(),
    to: from() + wide,
    head: head ?? middle,
    playing: head !== null,
    cuts,
    notes: act.notes(),
    room,
  });
}

// Shows where it plays, or with `null` that it does not.
export function at(t) {
  if (drag) return;
  head = t;
  if (t !== null) middle = t;
  draw();
}

// Shows this moment, and all until `to` if that is given.
export function show(t, to = t) {
  middle = t;
  clearTimeout(loading);
  loading = setTimeout(() => {
    loading = null;
    draw();
  }, 80);
  if (to > t || fitted) wide = Math.max(NEAR, Math.min(end(), (to - t) * 1.7));
  fitted = to > t;
  draw();
}

const same = (a, b) => a.id === b.id && a.part === b.part;

// What is shown, for finding what is at a place in it.
export const view = () => ({ from: from(), to: from() + wide, cuts: act.cuts(), tracks: editor.tracks() });

function listen() {
  let down = null;
  node.addEventListener("pointerdown", (e) => {
    if (e.button) return;
    const on = stripAt(node, view(), e.clientX);
    down = { x: e.clientX, middle };
    if (on.edge) drag = { ...on, cut: { ...on.cut }, moved: false };
    e.preventDefault();
    node.setPointerCapture(e.pointerId);
  });
  node.addEventListener("pointermove", (e) => {
    const on = stripAt(node, view(), e.clientX);
    if (drag) {
      const { cut, edge } = drag;
      const least = cut.fade + 0.02;
      if (edge === "cut_out") cut.cut_out = Math.max(cut.fade / 2, Math.min(on.t, cut.cut_in - least));
      else cut.cut_in = Math.min(end(), Math.max(on.t, cut.cut_out + least));
      drag.moved = true;
      return draw();
    }
    if (down && head === null && (down.pulled || Math.abs(e.clientX - down.x) > 4)) {
      down.pulled = true;
      middle = Math.max(0, Math.min(end(), down.middle - ((e.clientX - down.x) / node.clientWidth) * wide));
      return draw();
    }
    node.style.cursor = on.edge ? "ew-resize" : "pointer";
  });
  node.addEventListener("pointerup", (e) => {
    const [was, pulled] = [drag, down?.pulled];
    [drag, down] = [null, null];
    if (was) return was.moved ? act.drop(was.cut) : draw();
    if (!pulled) act.go(Math.max(0, Math.min(end(), stripAt(node, view(), e.clientX).t)));
  });
  node.addEventListener("pointercancel", () => {
    [drag, down] = [null, null];
    draw();
  });
  // The wheel moves along the tracks, and with Ctrl it shows more or less of them.
  node.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const by = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
      if (e.ctrlKey || e.metaKey) wide = Math.max(3, Math.min(end(), wide * 1.0015 ** by));
      else if (head === null) middle = Math.max(0, Math.min(end(), middle + (by / 800) * wide));
      draw();
    },
    { passive: false },
  );
}
