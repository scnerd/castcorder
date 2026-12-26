// What a cut does on each track. A cut is {cut_out, cut_in, fade}, and may have `own`, how much
// later it falls on some tracks and its fades there (T6), or `quiet`, the only tracks that it
// silences, without taking out any time (T7).

const by = (cut, { by, fade, longer }) => ({ cut_out: cut.cut_out + by, cut_in: cut.cut_in + by, fade, longer });

// The fades on both sides of a cut: how long the side before it fades out and the one after it fades
// in. They cross over for `fade`, which is the shorter one, and one may be `longer` than that: [how
// much sooner it begins to fade out, how much later it is faded in] (T9).
const more = (cut) => cut.longer ?? [0, 0];
export const fades = (cut) => more(cut).map((m) => cut.fade + m);
// From where to where each side fades.
export const fadesOut = (cut) => [cut.cut_out - cut.fade / 2 - more(cut)[0], cut.cut_out + cut.fade / 2];
export const fadesIn = (cut) => [cut.cut_in - cut.fade / 2, cut.cut_in + cut.fade / 2 + more(cut)[1]];
// The same with these lengths.
export function withFades(cut, out, into) {
  const fade = Math.min(out, into);
  return { ...cut, fade, longer: [out - fade, into - fade] };
}
// The same with one of them reaching to `t`: `side` is 0 for the fade-out, 1 for the fade-in.
export function fadeTo(cut, side, t, most = Infinity) {
  const other = fades(cut)[1 - side];
  const far = side ? t - cut.cut_in : cut.cut_out - t;
  const long = Math.max(0.01, Math.min(most, far * 2 <= other ? far * 2 : far + other / 2));
  return side ? withFades(cut, other, long) : withFades(cut, long, other);
}

// What it does on one track, or nothing.
export function on(cut, track) {
  if (cut.quiet) return cut.quiet.includes(track) ? { ...cut, own: null } : null;
  const own = cut.own?.[track];
  return own ? by(cut, own) : cut;
}

export const steps = (made, track) =>
  made
    .map((c) => on(c, track))
    .filter(Boolean)
    .sort((a, b) => a.cut_out - b.cut_out);

// From the first moment that it changes on any track to the last.
export function reach(cut) {
  const all = [cut, ...Object.values((!cut.quiet && cut.own) || {}).map((own) => by(cut, own))];
  return [Math.min(...all.map((c) => fadesOut(c)[0])), Math.max(...all.map((c) => fadesIn(c)[1]))];
}

const meet = (a, b) => a && b && fadesOut(a)[0] < fadesIn(b)[1] && fadesOut(b)[0] < fadesIn(a)[1];

// Whether two of them run into each other on any of these tracks.
export const touch = (a, b, tracks) => tracks.some(({ name }) => meet(on(a, name), on(b, name)));

const removed = (c) => (c.quiet ? 0 : c.cut_in - c.cut_out);

// Where a moment of the recording is once cut, and what is heard at a moment after that. `made` is
// all the cuts, for everything that goes by the episode's time.
export const cutTo = (made, t) =>
  t - made.reduce((sum, c) => sum + (c.quiet ? 0 : Math.max(0, Math.min(t, c.cut_in) - c.cut_out)), 0);
export const cutFrom = (made, t) => made.reduce((now, c) => (!c.quiet && now > c.cut_out ? now + removed(c) : now), t);

// The stretches of a track that stay: from where to where, the fades at both ends, and how much
// later each comes once cut, which is never above zero.
export function stretches(steps, from, to) {
  const all = [];
  let [start, fadeIn, shift] = [from, 0, 0];
  for (const cut of [...steps, null]) {
    all.push({ from: start, to: cut ? fadesOut(cut)[1] : to, fadeIn, fadeOut: cut ? fades(cut)[0] : 0, shift });
    if (!cut) return all;
    [start, fadeIn, shift] = [fadesIn(cut)[0], fades(cut)[1], shift - removed(cut)];
  }
}

// A track as it will sound, between two moments of the recording: each stretch that stays fades over
// into the next, or into silence. `all` has the samples from the moment `start` on.
export function edited(all, start, rate, steps, from, to) {
  const n = (seconds) => Math.round(seconds * rate);
  const gone = steps.reduce((t, c) => t + (c.quiet ? 0 : n(c.cut_in) - n(c.cut_out)), 0);
  const out = new Float32Array(Math.max(1, n(to) - n(from) - gone));
  let first = n(from);
  let fade = 0; // of the cut before this stretch
  let shift = n(from); // where it goes, from where it was
  for (const cut of [...steps, null]) {
    const shared = cut ? n(cut.fade) : 0;
    const next = cut ? n(fades(cut)[0]) : 0;
    const end = cut ? n(cut.cut_out) - Math.floor(shared / 2) + shared : n(to);
    for (let i = first; i < end; i++) {
      let gain = 1;
      if (i - first < fade) gain *= Math.sin((((i - first + 0.5) / fade) * Math.PI) / 2);
      if (end - i <= next) gain *= Math.sin((((end - i - 0.5) / next) * Math.PI) / 2);
      out[i - shift] += (all[i - n(start)] || 0) * gain;
    }
    if (!cut) break;
    first = n(cut.cut_in) - Math.floor(shared / 2);
    if (!cut.quiet) shift += n(cut.cut_in) - n(cut.cut_out);
    fade = n(fades(cut)[1]);
  }
  return out;
}
