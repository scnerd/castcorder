// What a cut does on each track. A cut is {cut_out, cut_in, fade}, and may have `own`, how much
// later it falls on some tracks and its fade there (T6), or `quiet`, the only tracks that it
// silences, without taking out any time (T7).

const by = (cut, { by, fade }) => ({ cut_out: cut.cut_out + by, cut_in: cut.cut_in + by, fade });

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
  return [Math.min(...all.map((c) => c.cut_out - c.fade / 2)), Math.max(...all.map((c) => c.cut_in + c.fade / 2))];
}

const meet = (a, b) => a && b && a.cut_out - a.fade / 2 < b.cut_in + b.fade / 2 && b.cut_out - b.fade / 2 < a.cut_in + a.fade / 2;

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
    const fadeOut = cut ? cut.fade : 0;
    all.push({ from: start, to: cut ? cut.cut_out + fadeOut / 2 : to, fadeIn, fadeOut, shift });
    if (!cut) return all;
    [start, fadeIn, shift] = [cut.cut_in - cut.fade / 2, cut.fade, shift - removed(cut)];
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
    const next = cut ? n(cut.fade) : 0;
    const end = cut ? n(cut.cut_out) - Math.floor(next / 2) + next : n(to);
    for (let i = first; i < end; i++) {
      let gain = 1;
      if (i - first < fade) gain *= Math.sin((((i - first + 0.5) / fade) * Math.PI) / 2);
      if (end - i <= next) gain *= Math.sin((((end - i - 0.5) / next) * Math.PI) / 2);
      out[i - shift] += (all[i - n(start)] || 0) * gain;
    }
    if (!cut) break;
    first = n(cut.cut_in) - Math.floor(next / 2);
    if (!cut.quiet) shift += n(cut.cut_in) - n(cut.cut_out);
    fade = next;
  }
  return out;
}
