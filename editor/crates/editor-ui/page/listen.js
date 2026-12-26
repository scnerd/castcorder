// Listening to the episode as it is cut, from anywhere to the end. What goes is not heard. Around
// every cut it plays at normal speed, and in between as fast as the person wants (L9).
import { ask, attempt, state } from "/app.js";
import { tracks } from "/editor.js";
import { cutFrom, on, reach, steps, stretches } from "/removal.js";
import { stateOf } from "/scores.js";

const BEFORE = 1.4; // seconds at normal speed before a cut,
const AFTER = 1.1; // and after it
const MOST = 4; // cuts that are heard as one
const PIECE = 12; // seconds that are fetched and played at a time
const AHEAD = 4; // seconds that are always ready to be heard

const project = () => state.project;
export const isOut = (p) => p.choice === "cut" || p.choice === "outtake";

// All that is cut now, in time order: with `id` the small cuts, and with `part` the longer parts.
export function made() {
  const small = project()
    .cuts.filter((c) => ["accepted", "auto"].includes(stateOf(c)))
    .map((c) => ({ ...c.cut, own: c.own, quiet: c.quiet ? [c.who, ...c.also].filter(Boolean) : null, id: c.id, auto: c.auto }));
  const long = project()
    .parts.filter(isOut)
    .map(({ cut_out, cut_in, fade, longer, id }) => ({ cut_out, cut_in, fade, longer, part: id }));
  return [...small, ...long].sort((a, b) => a.cut_out - b.cut_out);
}

const last = (cut) => Math.max(...tracks().map((t) => on(cut, t.name)?.cut_in ?? 0));

// The first moment from `t` on that is not in the middle of a cut.
export function land(all, t) {
  for (const cut of all) if (!cut.quiet && reach(cut)[0] < t && last(cut) > t) t = last(cut);
  return Math.min(t, project().length);
}

// `seconds` of what is heard before `t`, from when on.
export function back(all, t, seconds) {
  for (const cut of [...all].reverse()) {
    if (cut.quiet || cut.cut_in > t) continue;
    if (t - cut.cut_in >= seconds) break;
    seconds -= t - cut.cut_in;
    t = cut.cut_out;
  }
  return Math.max(0, t - seconds);
}

// Cuts so close that one is heard while another is played are heard as one, as on the Cuts tab. A
// long row of them is parted where they are furthest apart.
function part(row) {
  if (row.length <= MOST) return [row];
  const apart = row.slice(1).map((cut, i) => reach(cut)[0] - reach(row[i])[1]);
  const at = apart.indexOf(Math.max(...apart)) + 1;
  return [...part(row.slice(0, at)), ...part(row.slice(at))];
}

// All of those, and from when to when it plays at normal speed for each.
function groups(all) {
  const rows = [];
  let end = -Infinity;
  for (const cut of all) {
    const [a, b] = reach(cut);
    if (a - end < around()) rows.at(-1).push(cut);
    else rows.push([cut]);
    end = Math.max(end, b);
  }
  const some = rows.flatMap(part).map((cuts) => {
    const all = cuts.map(reach);
    return { a: Math.min(...all.map(([a]) => a)), b: Math.max(...all.map(([, b]) => b)), cuts };
  });
  some.forEach((now, i) => {
    const [before, after] = [some[i - 1], some[i + 1]];
    now.from = Math.max(0, now.a - BEFORE, before ? before.to : 0);
    now.to = Math.min(project().length, now.b + AFTER, after ? (now.b + after.a) / 2 : Infinity);
  });
  return some;
}

// ---- where nobody says anything

let talk = []; // from when to when someone speaks, in time order and never overlapping
export function spoken(words) {
  talk = [];
  for (const [, , a, b] of words) {
    if (talk.length && a <= talk.at(-1)[1] + 0.06) talk.at(-1)[1] = Math.max(talk.at(-1)[1], b);
    else talk.push([a, b]);
  }
}

// The last quiet moment in the two seconds before `t`, so that a new piece starts between words.
function quiet(t) {
  for (let i = talk.length - 1; i >= 0; i--) {
    if (talk[i][0] > t) continue;
    if (talk[i][1] < t) return t;
    const gap = i ? (talk[i - 1][1] + talk[i][0]) / 2 : talk[i][0] - 0.05;
    return gap > t - 2 ? gap : t;
  }
  return t;
}

// ---- what is played, one stretch after the other
//
// A stretch is {kind, from, to, cuts, rate, pause}: what is heard of the recording between two
// moments without these cuts, and the silence before it.

export let speed = 1;
export const setSpeed = (to) => (speed = to);

function* run(from, to) {
  // The first one is short, so that it is heard at once.
  const much = PIECE * Math.max(1, speed);
  for (let long = PIECE / 2; from < to; long = Math.min(much, long * 2)) {
    const end = to - from < long + 2 ? to : Math.max(from + 1, quiet(from + long));
    yield { kind: "run", from, to: end, cuts: [], rate: speed };
    from = end;
  }
}

// On from `t`. `fresh` says whether cuts were never heard: those that no one approved play as
// recorded first.
export function* route(t, fresh) {
  const all = made();
  const rate = Math.min(1, speed);
  t = land(all, t);
  for (const { from, to, cuts } of groups(all)) {
    // Nobody is silenced again who was silenced before this.
    const left = cuts.filter((c) => (c.quiet ? c.cut_out >= t : reach(c)[0] >= t));
    if (!left.length) continue;
    if (from > t + 0.05) {
      yield* run(t, from);
      t = from;
    }
    if (left.some((c) => c.auto) && fresh(left)) {
      yield { kind: "before", from: t, to, cuts: left.filter((c) => !c.auto), rate, about: left };
      yield { kind: "after", from: t, to, cuts: left, rate, pause: 0.25, about: left };
    } else yield { kind: "edit", from: t, to, cuts: left, rate, about: left };
    t = to;
  }
  if (t < project().length - 0.05) yield* run(t, project().length);
}

// What it comes to: where each starts, what it takes, and whether it plays before and after.
export const ahead = (fresh) =>
  groups(made()).map(({ from, a, b, cuts }) => ({ starts: from, from: a, to: b, twice: cuts.some((c) => c.auto) && fresh(cuts) }));

const around = () => Math.max(BEFORE, state.preferences.around);

// A cut by itself, as recorded (without what else is cut around it) or with it cut.
export function alone(cut, which) {
  const same = (c) => (cut.part !== undefined ? c.part === cut.part : cut.id !== undefined && c.id === cut.id);
  const [a, b] = reach(cut);
  const others = made().filter((c) => !same(c) && (reach(c)[1] < a || reach(c)[0] > b));
  const from = land(others, Math.max(0, a - around()));
  const to = Math.min(project().length, b + around());
  const cuts = [...others, ...(which === "after" ? [cut] : [])].filter((c) => reach(c)[0] >= from && reach(c)[1] <= to);
  return { kind: which, from, to, cuts: cuts.sort((x, y) => x.cut_out - y.cut_out), rate: 1, about: [cut] };
}

// From one moment to another as it is now, at normal speed.
export function stretch(from, to, kind) {
  const all = made();
  from = land(all, from);
  // An end inside a cut is one before it.
  const over = all.find((c) => !c.quiet && reach(c)[0] < to && reach(c)[1] > to && reach(c)[0] >= from);
  if (over) to = over.cut_out;
  return { kind, from, to: Math.max(to, from + 0.05), cuts: all.filter((c) => reach(c)[0] >= from && reach(c)[1] <= to), rate: 1 };
}

// ---- the sound of a stretch

async function sound({ from, to, cuts, rate }) {
  const each = project().rate;
  const n = (seconds) => Math.round(seconds * each);
  const gone = cuts.reduce((t, c) => t + (c.quiet ? 0 : n(c.cut_in) - n(c.cut_out)), 0);
  const mix = new Float32Array(Math.max(1, n(to) - n(from) - gone));
  const one = async ({ index: track, name }) => {
    const stays = stretches(steps(cuts, name), from, to).filter((s) => s.to > s.from);
    const all = await Promise.all(stays.map((s) => ask("audio", { track, from: s.from, to: s.to })));
    stays.forEach(({ from: start, fadeIn, fadeOut, shift }, k) => {
      const data = new Float32Array(all[k]);
      const at = n(start + shift) - n(from);
      const [up, down] = [n(fadeIn), n(fadeOut)];
      for (let i = Math.max(0, -at); i < data.length && at + i < mix.length; i++) {
        let gain = 1;
        if (i < up) gain *= Math.sin((((i + 0.5) / up) * Math.PI) / 2);
        if (data.length - i <= down) gain *= Math.sin((((data.length - i - 0.5) / down) * Math.PI) / 2);
        mix[at + i] += data[i] * gain;
      }
    });
  };
  await Promise.all(tracks().map(one));
  return rate === 1 ? mix : faster(mix, rate, each);
}

// Faster at the same pitch: short frames laid closer together, each from where it goes on best
// from the one before (WSOLA).
export async function faster(from, rate, each) {
  const hop = Math.round(0.014 * each);
  const slack = Math.round(0.009 * each);
  const frames = Math.floor(from.length / rate / hop);
  if (frames < 3) return from;
  const to = new Float32Array((frames + 2) * hop);
  const curve = new Float32Array(2 * hop).map((_, i) => 0.5 - 0.5 * Math.cos((Math.PI * i) / hop));
  const [coarse, skip] = [Math.max(1, Math.round(each / 9600)), Math.max(1, Math.round(each / 8000))];
  let place = 0;
  for (let k = 0; k < frames; k++) {
    // The page goes on meanwhile.
    if (k % 60 === 59) await wait(0);
    let best = Math.round(k * hop * rate);
    if (k) {
      const on = place + hop; // what would have come next
      const fit = (at) => {
        let [same, power] = [0, 1e-6];
        for (let i = 0; i < 2 * hop; i += skip) {
          const v = from[at + i] || 0;
          same += v * (from[on + i] || 0);
          power += v * v;
        }
        return same / Math.sqrt(power);
      };
      let top = -Infinity;
      const look = (start, end, step) => {
        for (let at = Math.max(0, start); at <= end; at += step) {
          const v = fit(at);
          if (v > top) [top, best] = [v, at];
        }
      };
      const middle = best;
      look(middle - slack, middle + slack, coarse);
      look(best - coarse + 1, best + coarse - 1, 1);
    }
    for (let i = 0; i < 2 * hop; i++) to[k * hop + i] += (from[best + i] || 0) * (k || i >= hop ? curve[i] : 1);
    place = best;
  }
  return to.subarray(0, frames * hop);
}

// ---- playing

let context = null;
let turn = 0; // counts plays, so that an old one cannot go on
let row = []; // stretches that are playing or about to: {...stretch, starts, long, pace, source}
let busy = false;

export const playing = () => busy;

export function stop() {
  turn++;
  busy = false;
  for (const { source } of row) {
    source.onended = null;
    source.stop();
  }
  row = [];
}

const wait = (ms) => new Promise((done) => setTimeout(done, ms));

// The one that is heard now, and the moment of the recording that is.
function now() {
  const time = context.currentTime;
  const one = row.findLast((s) => s.starts <= time);
  if (!one) return null;
  const heard = Math.min(time - one.starts, one.long) * one.pace;
  return { one, t: Math.min(one.to, cutFrom(one.cuts, one.from + heard)) };
}

// Plays stretches behind each other. `moved(t, stretch)` hears where it is all the time, and
// `done()` that it came to the end by itself.
export async function play(stretches, moved, done) {
  stop();
  const mine = turn;
  busy = true;
  const each = project().rate;
  if (context?.sampleRate !== each) {
    context?.close();
    context = new AudioContext({ sampleRate: each });
  }
  if (context.state === "suspended") await context.resume();
  const load = async () => {
    const { value } = stretches.next();
    return value && { ...value, data: await sound(value) };
  };
  const tick = () => {
    if (mine !== turn) return;
    const at = now();
    row = row.filter((s) => s === at?.one || s.starts > context.currentTime);
    if (at) moved(at.t, at.one);
    if (mine === turn) requestAnimationFrame(tick);
  };
  let end = 0;
  let before = null;
  let next = load();
  requestAnimationFrame(tick);
  for (;;) {
    const one = await attempt(() => next);
    if (mine !== turn) return;
    if (!one) break;
    const { data, ...rest } = one;
    // Where it does not simply go on, a few milliseconds in and out make no click.
    const goes = before && before.to === one.from && before.rate === 1 && one.rate === 1 && !one.pause;
    const soft = Math.min(Math.round(each * 0.004), data.length >> 1);
    for (let i = 0; i < soft; i++) {
      if (!goes) data[i] *= i / soft;
      if (one.rate !== 1) data[data.length - 1 - i] *= i / soft;
    }
    const buffer = context.createBuffer(1, data.length, each);
    buffer.copyToChannel(data, 0);
    const source = context.createBufferSource();
    source.buffer = buffer;
    source.connect(context.destination);
    const starts = Math.max(end + (one.pause || 0), context.currentTime + 0.03);
    source.start(starts);
    const long = data.length / each;
    const heard = one.to - one.from - one.cuts.reduce((t, c) => t + (c.quiet ? 0 : c.cut_in - c.cut_out), 0);
    row.push({ ...rest, starts, long, pace: heard / long, source });
    end = starts + long;
    before = one;
    next = load();
    next.catch(() => {}); // it is awaited later
    while (mine === turn && end - context.currentTime > AHEAD) await wait(100);
    if (mine !== turn) return;
  }
  while (mine === turn && context.currentTime < end) await wait(30);
  if (mine !== turn) return;
  stop();
  done();
}
