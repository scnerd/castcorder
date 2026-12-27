// Pictures of the tracks: clips as a multitrack editor shows them, with the cut on top.

import { fades, fadesIn, fadesOut, on, reach, stretches } from "/removal.js";

const HEAD = 20; // height of a clip's title bar, and in a low row
const LOW = 13;

const probe = document.createElement("i");
probe.hidden = true;
document.documentElement.append(probe);
let colours = {};
export function readColours() {
  const names = ["cut", "ink", "soft", "line", "well", "panel", "on", "go"];
  for (let i = 0; i < 6; i++) names.push(`t${i}`, `t${i}body`, `t${i}wave`);
  for (const name of names) {
    probe.style.color = `var(--${name})`;
    colours[name] = getComputedStyle(probe).color;
  }
}

export const clock = (t) => {
  const s = Math.max(0, t);
  const h = Math.floor(s / 3600);
  const m = Math.floor(s / 60) % 60;
  const rest = (s % 60).toFixed(1).padStart(4, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${rest}` : `${m}:${rest}`;
};

function canvas(cv, h) {
  const w = cv.clientWidth;
  const d = devicePixelRatio || 1;
  if (cv.width !== Math.round(w * d) || cv.height !== Math.round(h * d)) {
    cv.width = Math.round(w * d);
    cv.height = Math.round(h * d);
    cv.style.height = `${h}px`;
  }
  const g = cv.getContext("2d");
  g.setTransform(d, 0, 0, d, 0, 0);
  g.clearRect(0, 0, w, h);
  return [g, w];
}

const font = (g, px, weight = 500) =>
  (g.font = `${weight} ${px}px Inter, "Segoe UI", system-ui, sans-serif`);

function shape(g, data, x0, x1, mid, half, colour) {
  const n = data.length;
  const w = x1 - x0;
  g.fillStyle = colour;
  for (let x = 0; x < w; x++) {
    const from = Math.floor((x / w) * n);
    const to = Math.max(from + 1, Math.floor(((x + 1) / w) * n));
    const step = Math.max(1, Math.floor((to - from) / 60));
    let top = 0;
    for (let k = from; k < to; k += step) top = Math.max(top, Math.abs(data[k] || 0));
    const y = Math.max(0.6, Math.min(1, Math.sqrt(top)) * half);
    g.fillRect(x0 + x, mid - y, 1, y * 2);
  }
}

// ---- frequencies

const ROWS = 96; // as the app sends them, the lowest first

const pixel = new OffscreenCanvas(1, 1).getContext("2d", { willReadFrequently: true });
function rgb(colour) {
  pixel.fillStyle = colour;
  pixel.fillRect(0, 0, 1, 1);
  return pixel.getImageData(0, 0, 1, 1).data;
}

// From the colour of the clip, where nothing is heard, to that of its waveform and on to the ink.
const shades = new Map();
function ramp(track) {
  const c = `t${track.colour}`;
  const key = [colours[`${c}body`], colours[`${c}wave`], colours.ink].join();
  if (!shades.has(key)) {
    const stops = [colours[`${c}body`], colours[`${c}wave`], colours.ink].map(rgb);
    const all = Array.from({ length: 256 }, (_, v) => {
      // The quietest third is mostly the noise of the room.
      const q = Math.max(0, v / 255 - 0.22) / 0.78;
      const [a, b, t] = q < 0.65 ? [stops[0], stops[1], (q / 0.65) ** 1.3] : [stops[1], stops[2], (q - 0.65) / 0.35];
      return [0, 1, 2].map((k) => a[k] + (b[k] - a[k]) * t);
    });
    shades.set(key, all);
  }
  return { key, all: shades.get(key) };
}

// Pictures of frequencies: {from, to, shades}, where `shades` is a column of rows for each step.
function painted(sound, track) {
  const { key, all } = ramp(track);
  if (sound.key === key) return sound.picture;
  const wide = sound.shades.length / ROWS;
  const picture = new OffscreenCanvas(wide, ROWS);
  const g = picture.getContext("2d");
  const data = g.createImageData(wide, ROWS);
  sound.shades.forEach((v, i) => {
    const at = ((ROWS - 1 - (i % ROWS)) * wide + Math.floor(i / ROWS)) * 4;
    [data.data[at], data.data[at + 1], data.data[at + 2]] = all[v];
    data.data[at + 3] = 255;
  });
  g.putImageData(data, 0, 0);
  Object.assign(sound, { key, picture });
  return picture;
}

// Draws what is heard from `a` to `b` between two places across.
function frequencies(g, sound, track, a, b, x0, x1, y, h) {
  if (!sound || x1 <= x0 || b <= a) return;
  const picture = painted(sound, track);
  const each = picture.width / (sound.to - sound.from);
  g.drawImage(picture, (a - sound.from) * each, 0, (b - a) * each, ROWS, x0, y, x1 - x0, h);
}

// How the room of a clip is shared out: the frequencies above the waveform, or only one of them.
// Both need some room to be of use.
export function split(mode, y, h) {
  if (mode === "wave") return { wave: [y, h] };
  if (mode === "spectrum" || h < 44) return { sound: [y, h] };
  const top = Math.round(h * 0.62);
  return { sound: [y, top], wave: [y + top, h - top] };
}

// Whether the window is so low that everything around the tracks has to be smaller.
const short = () => innerHeight < 820;

// Where things sit in a lane: ruler, tape, then a row for each track. With `view.room` the rows of
// both lanes are as high as makes them fill that, so that nothing is ever out of sight.
export function layout(main, view) {
  const { tracks, tape, room } = view;
  const many = tracks.length > 2;
  const above = (main) => (main ? 24 : 8) + (tape ? 30 : 0);
  const tall = (track) => !many || view.about.includes(track.index);
  const high = (main, track) =>
    main ? (tall(track) ? (many ? 104 : 122) : 62) : tall(track) ? (many ? 72 : 80) : 50;
  let size = innerWidth >= 700 ? 1 : 0.75;
  if (room) {
    const both = (of) => of(true) + of(false);
    const fixed = both(above) + 2 * (6 * tracks.length + 4);
    size = (room - fixed) / both((main) => tracks.reduce((t, track) => t + high(main, track), 0));
  }
  const top = above(main);
  let y = top;
  const rows = tracks.map((track) => {
    // Lower than this there is nothing left to see, so then the lanes scroll after all.
    const h = Math.max(tall(track) ? 26 : 18, Math.floor(high(main, track) * Math.min(size, 2.4)));
    const row = { y, h, head: h < 46 ? LOW : HEAD, track };
    y += row.h + 6;
    return row;
  });
  return { top, rows, all: y + 4 };
}

const across = (view, w) => (t) => ((t - view.from) / (view.to - view.from)) * w;

function clip(g, { track, y, h, head }, x0, x1, name) {
  const c = `t${track.colour}`;
  g.save();
  g.beginPath();
  g.roundRect(x0, y, x1 - x0, h, 5);
  g.clip();
  g.fillStyle = colours[`${c}body`];
  g.fillRect(x0, y, x1 - x0, h);
  g.fillStyle = colours[c];
  g.fillRect(x0, y, x1 - x0, head);
  if (name) {
    font(g, head < HEAD ? 10.5 : 13);
    g.fillStyle = colours.on;
    g.fillText(name, Math.max(x0, 0) + 8, y + head * 0.72);
  }
}

// Where a track has nothing: what the session leaves out or has muted (V3).
function empty(g, spans, x, y, h, left, right) {
  g.save();
  g.beginPath();
  for (const [from, to] of spans) {
    const [a, b] = [Math.max(left, x(from)), Math.min(right, x(to))];
    if (b - a > 1) g.rect(a, y, b - a, h);
  }
  g.clip();
  g.globalAlpha = 1;
  g.fillStyle = colours.well;
  g.fillRect(left, y, right - left, h);
  g.strokeStyle = colours.line;
  g.lineWidth = 1;
  g.beginPath();
  for (let at = left - h - ((left - h) % 9); at < right; at += 9) {
    g.moveTo(at, y + h);
    g.lineTo(at + h, y);
  }
  g.stroke();
  g.restore();
}

function curve(g, a, b, y, h, falling) {
  g.beginPath();
  for (let k = 0; k <= 24; k++) {
    const q = k / 24;
    const v = falling ? Math.cos((q * Math.PI) / 2) : Math.sin((q * Math.PI) / 2);
    g[k ? "lineTo" : "moveTo"](a + (b - a) * q, y + h - v * h);
  }
  g.stroke();
}

// The tape measure: from what is said before to what is said after.
// Beside others there is no room for a number next to it, so a short one gets a small number.
function measure(g, w, x0, x1, y, seconds, floor, many) {
  let label = `${seconds.toFixed(2)} s`;
  font(g, 14, 600);
  let wide = g.measureText(label).width;
  const tight = many && x1 - x0 <= wide + 12;
  if (tight) {
    label = seconds.toFixed(1);
    font(g, 12, 600);
    wide = g.measureText(label).width;
  }
  const mid = (x0 + x1) / 2;
  const fits = tight || x1 - x0 > wide + 12;
  g.strokeStyle = g.fillStyle = colours.ink;
  g.lineWidth = 1.5;
  g.beginPath();
  for (const x of [x0, x1]) {
    g.moveTo(x, y - 9);
    g.lineTo(x, y + 9);
  }
  g.moveTo(x0, y);
  if (!tight) g.lineTo(fits ? mid - wide / 2 - 5 : x1, y);
  if (fits && !tight) {
    g.moveTo(mid + wide / 2 + 5, y);
    g.lineTo(x1, y);
  }
  g.stroke();
  g.fillText(label, fits ? mid - wide / 2 : Math.min(x1 + 8, w - wide - 4), y + 5);
  g.save();
  g.globalAlpha = 0.55;
  g.lineWidth = 1;
  g.setLineDash([3, 4]);
  g.beginPath();
  for (const x of [x0, x1]) {
    g.moveTo(x, y + 9);
    g.lineTo(x, floor);
  }
  g.stroke();
  g.restore();
}

function needle(g, x, h) {
  g.fillStyle = colours.ink;
  g.fillRect(x - 0.75, 0, 1.5, h);
  g.beginPath();
  g.moveTo(x - 6, 0);
  g.lineTo(x + 6, 0);
  g.lineTo(x, 9);
  g.fill();
}

// The rows on which a cut is moved as one: all of them, or each by itself where the speakers are
// unlocked, or only that of the one it silences. `track` is for one that has edges of its own.
function holds({ cut, main }, rows) {
  if (cut.quiet) return rows.filter((r) => cut.quiet.includes(r.track.name)).map((row) => ({ rows: [row], cut, track: null }));
  if (main === null) return [{ rows, cut, track: null }];
  return rows.map((row) => ({ rows: [row], cut: on(cut, row.track.name), track: row.track.name === main ? null : row.track.name }));
}

// `view`: from, to, tracks [{index, name, colour}], about, tape, breaths, playing, head,
// cuts [{id, cut, on, now, main}], which are heard together, with the track that the others go by
// in `main` if they are unlocked,
// made, all cuts that are made in what is shown, gaps [{at, left}], with what the cuts leave of them,
// after(t), where a moment of the recording is once cut, steps(track), what the cuts do on a track,
// take(track, from, to) and edited(track)
export function drawBefore(cv, view) {
  const { cuts, tape } = view;
  const L = layout(true, view);
  const [g, w] = canvas(cv, L.all);
  const x = across(view, w);
  const step = [0.5, 1, 2, 5, 10].find((s) => (w / (view.to - view.from)) * s > 70) || 20;
  font(g, 13);
  g.fillStyle = colours.soft;
  for (let t = Math.ceil(view.from / step) * step; t < view.to; t += step) {
    g.fillRect(x(t), 14, 1, 8);
    if (x(t) < w - 50) g.fillText(clock(t).replace(/\.0$/, ""), x(t) + 4, 16);
  }
  for (const row of L.rows) {
    const { y, h, head, track } = row;
    const [body, bh] = [y + head, h - head];
    clip(g, row, -8, w + 8, track.name);
    let said = -Infinity; // one breath can come in pieces
    for (const [who, a, b] of view.breaths) {
      if (who !== track.index || b < view.from || a > view.to || x(a) < said) continue;
      font(g, 13);
      g.fillStyle = colours.soft;
      said = Math.max(3, x(a)) + g.measureText("breath ").width;
      g.fillText("breath", Math.max(3, x(a)), y + h - 7);
    }
    const show = split(view.mode, body, bh);
    if (show.sound) frequencies(g, view.sound(track.index), track, view.from, view.to, 0, w, ...show.sound);
    if (show.wave) {
      const [top, tall] = show.wave;
      const data = view.take(track.index, view.from, view.to);
      shape(g, data, 0, w, top + tall / 2, Math.max(1, tall / 2 - (show.sound ? 2 : 4)), colours[`t${track.colour}wave`]);
    }
    empty(g, track.gaps, x, body, bh, 0, w);
    // What goes is dimmed, as a trimmed clip is.
    g.globalAlpha = 0.62;
    g.fillStyle = colours.well;
    const own = view.steps(track);
    for (const { cut_out, cut_in } of own) g.fillRect(x(cut_out), y, x(cut_in) - x(cut_out), h);
    g.restore();
    g.globalAlpha = 1;
    g.strokeStyle = colours.cut;
    g.lineWidth = 2;
    for (const cut of own) {
      curve(g, ...fadesOut(cut).map(x), body + 2, bh - 4, true);
      curve(g, ...fadesIn(cut).map(x), body + 2, bh - 4, false);
    }
  }
  const floor = L.all - 10;
  // The one that is worked on goes on top.
  for (const one of [...cuts].sort((a, b) => a.now - b.now)) {
    const { on: is, now } = one;
    for (const { rows, cut, track } of holds(one, L.rows)) {
      const [first, last] = [rows[0], rows.at(-1)];
      const [high, low] = [first.y, rows.length === L.rows.length ? floor : last.y + last.h];
      const grip = first.y + first.head + (first.h - first.head) / 2;
      const reach = Math.min(18, (first.h - first.head) / 2);
      const [begins, ends] = [fadesOut(cut)[0], fadesIn(cut)[1]];
      const [out, back] = [x(cut.cut_out), x(cut.cut_in)];
      g.globalAlpha = is ? 1 : 0.4;
      for (const [edge, end] of [
        [out, x(begins)],
        [back, x(ends)],
      ]) {
        g.fillStyle = colours.cut;
        g.fillRect(edge - 1, high, 2, low - high);
        g.beginPath();
        g.roundRect(edge - 8, grip - reach, 16, 2 * reach, 4);
        g.fill();
        g.fillStyle = colours.on;
        for (const k of [-2.5, 1.5]) g.fillRect(edge + k, grip - reach * 0.4, 1.5, reach * 0.8);
        // The fade handle is a square on the clip's top edge.
        g.fillStyle = colours.cut;
        g.beginPath();
        g.roundRect(end - 7, high + first.head / 2 - 7, 14, 14, 3);
        g.fill();
      }
      if (cuts.length > 1 && now && !track) {
        g.fillStyle = colours.ink;
        g.fillRect(out, high - 4, back - out, 4);
      }
      g.globalAlpha = 1;
      font(g, 13, 600);
      const label = is ? `fade ${[...new Set(fades(cut).map((f) => f.toFixed(2)))].join(" / ")} s` : "left out";
      const wide = g.measureText(label).width;
      if (back - out > wide + 22 && first.h - first.head > 30) {
        g.fillStyle = colours.cut;
        g.fillText(label, (out + back) / 2 - wide / 2, high + first.head + 15);
      } else if (cuts.length === 1) {
        g.fillStyle = colours.on;
        g.fillText(label, Math.min(w - wide - 4, x(ends) + 13), high + first.head * 0.72);
      }
    }
  }
  if (tape) for (const { at } of view.gaps) measure(g, w, x(at[0]), x(at[1]), L.top - 16, at[1] - at[0], floor, view.gaps.length > 1);
  if (view.playing === "before") needle(g, x(view.head), L.all);
}

// The frequencies as cut: each stretch that stays, faded in over the end of the one before.
function after(g, sound, track, x, stays, [y, h]) {
  for (const { from, to, fadeIn: fade, shift } of stays) {
    const place = (t) => x(t + shift);
    const steps = Math.ceil(place(from + fade) - place(from));
    for (let k = 0; k < steps; k++) {
      const [a, b] = [from + (fade * k) / steps, from + (fade * (k + 1)) / steps];
      g.globalAlpha = Math.sin((((k + 0.5) / steps) * Math.PI) / 2);
      frequencies(g, sound, track, a, b, place(a), place(b), y, h);
    }
    g.globalAlpha = 1;
    frequencies(g, sound, track, from + fade, to, place(from + fade), place(to), y, h);
  }
}

// As cut: the clips overlap for the length of each fade.
export function drawAfter(cv, view) {
  const { tape } = view;
  const L = layout(false, view);
  const [g, w] = canvas(cv, L.all);
  const x = across(view, w);
  const end = x(view.after(view.to));
  for (const row of L.rows) {
    const { y, h, head, track } = row;
    const [body, bh] = [y + head, h - head];
    // A silence may begin before what is shown, or end after it.
    const stays = stretches(view.steps(track), view.from, view.to).filter((s) => s.to > s.from);
    const places = stays.map(({ from, to, shift }) => [from > view.from ? x(from + shift) : -8, x(to + shift)]);
    places.forEach(([from, to], i) => {
      clip(g, row, from, to, i ? "" : track.name);
      g.restore();
    });
    const show = split(view.mode, body, bh);
    if (show.sound) after(g, view.sound(track.index), track, x, stays, show.sound);
    const fades = stays.flatMap(({ from, to, fadeIn, fadeOut, shift }) => [
      { a: x(from + shift), b: x(from + fadeIn + shift), falling: false },
      { a: x(to - fadeOut + shift), b: x(to + shift), falling: true },
    ]).filter(({ a, b }) => b > a);
    g.fillStyle = colours[`t${track.colour}`];
    g.globalAlpha = 0.3;
    // A fade out goes with the fade in over it, unless the track falls silent.
    for (const { a, b, falling } of fades)
      if (falling || !fades.some((f) => f.falling && Math.abs(f.a - a) < 1)) g.fillRect(a, body, b - a, bh);
    g.globalAlpha = 1;
    if (show.wave) {
      const [top, tall] = show.wave;
      const data = view.edited(track);
      g.save();
      g.beginPath();
      for (const [from, to] of places) g.rect(from, y, to - from, h);
      g.clip();
      shape(g, data, 0, end, top + tall / 2, Math.max(1, tall / 2 - (show.sound ? 2 : 4)), colours[`t${track.colour}wave`]);
      g.restore();
    }
    for (const { from, to, shift } of stays)
      empty(g, track.gaps, (t) => x(Math.max(from, Math.min(to, t)) + shift), body, bh, 0, Math.min(w, end));
    g.strokeStyle = colours.cut;
    g.lineWidth = 2;
    for (const { a, b, falling } of fades) curve(g, a, b, body + 2, bh - 4, falling);
  }
  if (tape)
    for (const { at, left } of view.gaps) {
      const from = x(view.after(at[0]));
      measure(g, w, from, from + x(view.from + left), L.top - 16, left, L.all - 10, view.gaps.length > 1);
    }
  if (view.playing === "after") needle(g, x(view.head), L.all);
}

// Where the squares of the two fades are, never on the edges of the cut.
const knobs = (cut, x) => [Math.min(x(fadesOut(cut)[0]), x(cut.cut_out) - 9), Math.max(x(fadesIn(cut)[1]), x(cut.cut_in) + 9)];

// Where the mouse is on the tracks, and the edge of a cut that is there, if any.
export function stripAt(cv, { from, to, cuts, tracks, notes = [] }, { clientX, clientY }) {
  const box = cv.getBoundingClientRect();
  const x = across({ from, to }, box.width);
  const px = clientX - box.left;
  const edges = cuts.flatMap((cut) => ["cut_out", "cut_in"].map((edge) => ({ cut, edge, far: Math.abs(x(cut[edge]) - px) })));
  const [near] = edges.sort((a, b) => b.cut.now - a.cut.now || a.far - b.far).filter(({ far }) => far <= (tracks.length ? 8 : 0));
  // A marker is taken by its flag at the top.
  const note = clientY - box.top < RULER && notes.find(([t]) => px > x(t) - 5 && px < x(t) + 14);
  const tall = (box.height - RULER) / tracks.length;
  const row = Math.floor((clientY - box.top - RULER) / tall);
  // A fade is taken by its square, at the top of a track.
  if (!note && tracks[row] && clientY - box.top - RULER - row * tall < 14)
    for (const cut of cuts) {
      const there = cut.on && on(cut, tracks[row].name);
      const side = there ? knobs(there, x).findIndex((at) => Math.abs(at - px) <= 7) : -1;
      if (side >= 0) return { t: from + (px / box.width) * (to - from), track: tracks[row].index, cut, side };
    }
  return { t: from + (px / box.width) * (to - from), track: tracks[row]?.index, ...(note ? { note } : { cut: near?.cut, edge: near?.edge }) };
}

// The tracks around the playhead. `tiles` has the pictures: {from, to, peaks, sounds}. `cuts` is all
// that goes or may go, `on` if it goes, and `now` for the one that is worked on. `words` is what is
// said: {track, text, from, to, mark, now}. `tags` stand over a cut: {text, from, to, kind}.
// `notes` are the markers: [when, what it says, whose track]. `chosen` is what is selected, and `light` what is pointed
// at.
export function drawStrip(cv, { tiles, tracks, mode, from, to, head, playing, cuts, notes, words, chosen, light, tags, room }) {
  const fair = room ? Math.min(100, (room - RULER) / tracks.length - 4) : tracks.length > 3 ? 34 : 48;
  // The words are left out where there is no room to read them.
  const line = cv.clientWidth / (to - from) > 45 && (!room || fair > 38) ? 17 : 0;
  const each = Math.max(22, Math.floor(room ? fair - line : fair));
  const h = RULER + tracks.length * (each + line + 4);
  const [g, w] = canvas(cv, h);
  const x = across({ from, to }, w);
  const step = [0.5, 1, 2, 5, 10, 30, 60, 120, 300, 600].find((s) => (w / (to - from)) * s > 74) || 1200;
  font(g, 12);
  for (let t = Math.max(0, Math.ceil(from / step) * step); t < to; t += step) {
    g.fillStyle = colours.soft;
    g.fillRect(x(t), RULER - 7, 1, 6);
    g.fillText(clock(t).replace(/\.0$/, ""), x(t) + 4, RULER - 5);
  }
  const shown = cuts.filter((c) => reach(c)[1] > from && reach(c)[0] < to);
  tracks.forEach((track, i) => {
    const y = RULER + i * (each + line + 4);
    g.save();
    g.beginPath();
    g.roundRect(0, y, w, each + line, 4);
    g.clip();
    if (line) {
      g.fillStyle = colours.panel;
      g.fillRect(0, y + each, w, line);
      const own = words.filter((word) => word.track === track.index);
      font(g, 12);
      own.forEach((word, k) => {
        const [a, b] = [x(word.from), x(word.to)];
        const wide = Math.max(8, (own[k + 1] ? x(own[k + 1].from) : a + 999) - a - 3);
        const long = Math.min(wide, g.measureText(word.text).width);
        if (word.now) {
          g.fillStyle = colours.go;
          g.fillRect(a - 1, y + each, Math.max(long, b - a) + 2, line);
        }
        const gone = word.mark === "gone" || word.mark === "small";
        g.fillStyle = word.now ? colours.on : gone ? colours.soft : colours.ink;
        g.fillText(word.text, a, y + each + 12.5, wide);
        if (!gone) return;
        g.fillStyle = colours.cut;
        g.fillRect(a, y + each + 8, long, 1.5);
      });
    }
    g.fillStyle = colours[`t${track.colour}body`];
    g.fillRect(0, y, w, each);
    const show = split(mode, y, each);
    for (const { from: a, to: b, peaks, sounds } of tiles) {
      const [start, end] = [Math.max(a, from), Math.min(b, to)];
      if (end <= start) continue;
      if (show.sound) frequencies(g, sounds.get(track.index), track, start, end, x(start), x(end), ...show.sound);
      const data = peaks?.[track.index];
      if (!show.wave || !data) continue;
      const [top, tall] = show.wave;
      const place = (t) => Math.round(((t - a) / (b - a)) * data.length);
      shape(g, data.slice(place(start), place(end) + 1), x(start), x(end), top + tall / 2, tall / 2 - 2, colours[`t${track.colour}wave`]);
    }
    empty(g, track.gaps, x, y, each, 0, w);
    for (const cut of shown) {
      const there = on(cut, track.name);
      if (!there) continue;
      const [a, b] = [x(there.cut_out), x(there.cut_in)];
      g.globalAlpha = cut.on ? 0.7 : 0.35;
      g.fillStyle = colours.well;
      g.fillRect(a, y, b - a, each);
      g.globalAlpha = cut.on ? 0.16 : 0.1;
      g.fillStyle = colours.cut;
      g.fillRect(a, y, b - a, each);
      g.globalAlpha = 1;
      g.fillRect(a - 1, y, cut.now ? 3 : 2, each);
      g.fillRect(b - 1, y, cut.now ? 3 : 2, each);
      if (!cut.on) continue;
      g.strokeStyle = colours.cut;
      g.lineWidth = 1.5;
      curve(g, ...fadesOut(there).map(x), y + 2, each - 4, true);
      curve(g, ...fadesIn(there).map(x), y + 2, each - 4, false);
      // The squares that make each fade longer or shorter.
      for (const t of knobs(there, x)) {
        g.beginPath();
        g.roundRect(t - 5, y + 1, 10, 10, 2);
        g.fill();
      }
    }
    const cover = (span, colour, alpha) => {
      g.globalAlpha = alpha;
      g.fillStyle = colour;
      g.fillRect(x(span.from), y, Math.max(2, x(span.to) - x(span.from)), each + line);
      g.globalAlpha = 1;
    };
    if (chosen) cover(chosen, colours.go, 0.25);
    if (light?.track === track.index) cover(light, colours.ink, 0.18);
    g.restore();
    font(g, 12);
    g.fillStyle = colours.ink;
    g.fillText(track.name, 6, y + 13);
  });
  for (const cut of shown) {
    if (!cut.now) continue;
    g.fillStyle = colours.cut;
    for (const edge of [x(cut.cut_out), x(cut.cut_in)]) {
      g.beginPath();
      g.roundRect(edge - 6, RULER - 5, 13, 14, 3);
      g.fill();
    }
  }
  g.fillStyle = colours.cut;
  for (const [t, , who] of notes) {
    if (t < from || t > to) continue;
    // One that is about a track stands out there.
    const row = tracks.findIndex((track) => track.name === who);
    g.globalAlpha = row < 0 ? 1 : 0.35;
    g.fillRect(x(t) - 1, 0, 2, h);
    g.globalAlpha = 1;
    if (row >= 0) g.fillRect(x(t) - 1.5, RULER + row * (each + line + 4), 3, each + line);
    g.beginPath();
    g.moveTo(x(t), 0);
    g.lineTo(x(t) + 12, 5);
    g.lineTo(x(t), 10);
    g.fill();
  }
  font(g, 12);
  for (const { text, from: a, to: b, kind } of tags) {
    if (b < from || a > to) continue;
    const wide = g.measureText(text).width + 14;
    const left = Math.max(0, Math.min(w - wide, x((a + b) / 2) - wide / 2));
    g.fillStyle = { before: colours.ink, after: colours.go }[kind] ?? colours.panel;
    g.beginPath();
    g.roundRect(left, 1, wide, RULER - 3, 5);
    g.fill();
    g.fillStyle = { before: colours.panel, after: colours.on }[kind] ?? colours.ink;
    g.fillText(text, left + 7, RULER - 6);
  }
  g.globalAlpha = playing ? 1 : 0.55;
  if (head >= from && head <= to) needle(g, x(head), h);
  g.globalAlpha = 1;
}
const RULER = 20;

const FOOT = 16; // the strip along the bottom where the cuts are marked

// Where in the episode a click on it is, how close counts as on something, and whether it is on the
// strip of marks.
export function overAt(cv, e, length) {
  const box = cv.getBoundingClientRect();
  return {
    t: ((e.clientX - box.left) / box.width) * length,
    reach: (5 / box.width) * length,
    marks: e.clientY > box.bottom - FOOT,
  };
}

// The whole episode, with its longer parts as blocks and a mark for each cut. `cut` and `part` are
// the ones on screen. `heard` has from when to when the person has listened, and `head` is where it
// plays. `seen` is what the tracks below show.
export function drawOver(cv, { peaks, tracks, length, cuts, parts, notes, heard, head, seen, cut, part }) {
  const shown = tracks.filter((t) => peaks[t.index]);
  const each = short() ? 9 : shown.length > 3 ? 14 : 20;
  const h = shown.length * (each + 3) + 3 + FOOT;
  const [g, w] = canvas(cv, h);
  shown.forEach((track, i) => {
    const y = 3 + i * (each + 3);
    g.fillStyle = colours[`t${track.colour}body`];
    g.beginPath();
    g.roundRect(0, y, w, each, 3);
    g.fill();
    const mid = y + each / 2;
    shape(g, peaks[track.index], 0, w, mid, each / 2 - 1, colours[`t${track.colour}wave`]);
  });
  const x = (t) => (t / length) * w;
  const y = h - FOOT;
  // A part that goes is dimmed. One that stays, or has no answer yet, only has an outline.
  for (const p of parts) {
    const a = Math.floor(x(p.cut_out));
    const wide = Math.max(4, Math.ceil(x(p.cut_in)) - a);
    const now = p.id === part;
    if (p.choice === "cut" || p.choice === "outtake") {
      g.globalAlpha = 0.75;
      g.fillStyle = colours.well;
      g.fillRect(a, 0, wide, y - 1);
    }
    g.globalAlpha = p.choice === "keep" && !now ? 0.45 : 1;
    g.strokeStyle = now ? colours.cut : p.choice === "open" ? colours.ink : colours.soft;
    g.lineWidth = now ? 2 : 1;
    g.strokeRect(a + 1, 1, wide - 2, y - 3);
    if (p.marker !== null) {
      g.fillStyle = colours.cut;
      g.beginPath();
      g.moveTo(a - 1, 0);
      g.lineTo(a + 9, 0);
      g.lineTo(a + 4, 8);
      g.fill();
    }
  }
  g.globalAlpha = 1;
  for (const pass of [false, true]) {
    for (const c of cuts) {
      const now = c.id === cut;
      if (now !== pass) continue;
      const px = x(c.cut.cut_out);
      g.globalAlpha = c.decision === "open" || now ? 1 : 0.6;
      g.fillStyle = now ? colours.cut : c.auto ? colours.go : c.decision === "open" ? colours.soft : colours.ink;
      if (now) g.fillRect(px - 1, 0, 2, h);
      if (c.decision === "rejected" && !now) g.fillRect(px - 1, y + 9, 2, 4);
      else g.fillRect(px - (now ? 2 : 1), y + 2, now ? 4 : 2, 11);
      if (c.marker !== null) {
        g.fillStyle = colours.cut;
        g.beginPath();
        g.moveTo(px - 4, y - 6);
        g.lineTo(px + 4, y - 6);
        g.lineTo(px, y + 1);
        g.fill();
      }
    }
  }
  g.fillStyle = colours.cut;
  for (const t of notes) {
    g.beginPath();
    g.moveTo(x(t), 0);
    g.lineTo(x(t) + 9, 4);
    g.lineTo(x(t), 8);
    g.fill();
  }
  g.globalAlpha = 1;
  // What was listened to, along the very bottom.
  g.fillStyle = colours.go;
  for (const [a, b] of heard) g.fillRect(x(a), h - 3, Math.max(1, x(b) - x(a)), 3);
  if (seen) {
    g.strokeStyle = colours.ink;
    g.lineWidth = 1;
    g.strokeRect(x(seen.from) + 0.5, 0.5, Math.max(5, x(seen.to) - x(seen.from)), h - 1);
  }
  if (head !== null) {
    g.fillStyle = colours.ink;
    g.fillRect(x(head) - 1, 0, 2, h);
  }
}

// A dot for each cut, stacked where it scores, and the line from which they are accepted unheard.
// The shapes differ as well as the colours. Gives back where each dot is.
export function drawDots(cv, { dots, from, to, line, trusted, ticks }) {
  const high = short() ? 40 : 58;
  const [g, w] = canvas(cv, high + 14);
  // The slider under it has a round handle, whose middle does not reach the ends.
  const edge = 8;
  const x = (at) => edge + ((at - from) / (to - from)) * (w - 2 * edge);
  const order = ["accepted", "auto", "open", "rejected"];
  const sorted = [...dots].sort((a, b) => order.indexOf(a.state) - order.indexOf(b.state));
  // The largest dots with which the highest stack still fits.
  let size = 10;
  let stacks;
  for (; ; size--) {
    stacks = new Map();
    for (const dot of sorted) {
      const column = Math.floor(x(dot.at) / size);
      stacks.set(column, [...(stacks.get(column) || []), dot]);
    }
    if (size <= 3 || Math.max(...[...stacks.values()].map((s) => s.length)) * size <= high) break;
  }
  if (line !== null) {
    g.globalAlpha = 0.14;
    g.fillStyle = colours.go;
    g.fillRect(x(line), 0, w - x(line), high);
    g.globalAlpha = 1;
    g.fillRect(x(line) - 1, 0, 2, high);
  }
  if (trusted) {
    g.strokeStyle = colours.ink;
    g.lineWidth = 1.5;
    g.setLineDash([4, 3]);
    g.beginPath();
    g.moveTo(x(trusted), 0);
    g.lineTo(x(trusted), high);
    g.stroke();
    g.setLineDash([]);
    font(g, 11);
    g.fillStyle = colours.ink;
    const right = x(trusted) > w - 70;
    g.textAlign = right ? "right" : "left";
    g.fillText("suggested", x(trusted) + (right ? -4 : 4), 9);
    g.textAlign = "left";
  }
  const spots = [];
  let now = null;
  for (const [column, stack] of stacks) {
    // A stack that is still too high is pushed together.
    const step = Math.min(size, (high - size) / Math.max(1, stack.length - 1));
    stack.forEach((dot, i) => {
      const spot = { x: (column + 0.5) * size, y: high - size / 2 - i * step, id: dot.id };
      spots.push(spot);
      if (dot.now) now = spot;
      const r = size / 2 - 0.7;
      g.fillStyle = dot.state === "open" ? colours.soft : colours.go;
      g.strokeStyle = dot.state === "rejected" ? colours.cut : colours.go;
      g.lineWidth = Math.min(1.8, size / 4);
      g.beginPath();
      if (dot.state === "rejected") {
        const d = r * 0.75;
        g.moveTo(spot.x - d, spot.y - d);
        g.lineTo(spot.x + d, spot.y + d);
        g.moveTo(spot.x + d, spot.y - d);
        g.lineTo(spot.x - d, spot.y + d);
        g.stroke();
      } else if (dot.state === "auto") {
        g.arc(spot.x, spot.y, r - g.lineWidth / 2, 0, 7);
        g.stroke();
      } else {
        g.arc(spot.x, spot.y, r, 0, 7);
        g.fill();
      }
    });
  }
  if (now) {
    g.strokeStyle = colours.ink;
    g.lineWidth = 2;
    g.beginPath();
    g.arc(now.x, now.y, size / 2 + 2, 0, 7);
    g.stroke();
  }
  font(g, 11);
  g.fillStyle = colours.soft;
  g.textAlign = "center";
  let last = -30;
  for (const [at, text] of ticks) {
    if (at < from || at > to || x(at) - last < 26) continue;
    last = x(at);
    g.fillText(text, Math.max(8, Math.min(w - 8, last)), high + 12);
  }
  g.textAlign = "left";
  return spots;
}

// What the pointer is over: `{id, part, track}`, an edge or a fade handle of one of the cuts, of one
// track if that has its own, or nothing.
export function grab(cv, view, px, py) {
  const x = across(view, cv.clientWidth);
  const L = layout(true, view);
  const all = view.cuts
    .filter((c) => c.on || c.now)
    .flatMap((one) => holds(one, L.rows).map((hold) => ({ ...hold, id: one.id, now: one.now })))
    // Just above the first row still counts, and so does the space under each.
    .filter(({ rows }) => py >= rows[0].y - 6 && (rows.at(-1) === L.rows.at(-1) || py < rows.at(-1).y + rows.at(-1).h));
  const near = (list, reach) => {
    const [best] = all
      .flatMap(({ id, cut, now, track }) => list(cut).map(([part, t]) => ({ id, part, track, now, far: Math.abs(x(t) - px) })))
      .sort((a, b) => a.far - b.far || b.now - a.now);
    return best?.far <= reach ? best : null;
  };
  const ends = (cut) => [
    ["fade_out", fadesOut(cut)[0]],
    ["fade_in", fadesIn(cut)[1]],
  ];
  const edges = ({ cut_out, cut_in }) => [
    ["cut_out", cut_out],
    ["cut_in", cut_in],
  ];
  const title = all.some(({ rows: [row] }) => py < row.y + row.head + 2);
  return (title && near(ends, 14)) || near(edges, title ? 10 : 14);
}
