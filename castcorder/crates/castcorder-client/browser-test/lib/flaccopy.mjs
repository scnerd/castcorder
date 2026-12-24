// Guests' FLAC copies (cast-4yhj): every guest whose page is not the host
// machine's own, nor a phone's (walkthrough, 2026-12-23; app guests before),
// sends each audio track first as a 24-bit FLAC copy, every sample the
// float WAV's to the nearest 24-bit step, then the WAV itself as
// `<track>-original`. The host aligns from the copy as soon as it is in,
// then again from the original once that arrives, still one track; and the
// guest's store is empty once the original is delivered.
import { join } from 'node:path';
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { parseWav } from '../analyze.mjs';
import { waitFor, check, unfold, opfsNames, callDir, flacInfo } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

export async function flacCopyChecks() {
  const { HTTP, LIB, link } = await ownHost('flac-copy', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const P = await openGuest('P', [], HTTP, undefined, 'P', '&room=flac-copy');
  const G = await openGuest('G', [], base, undefined, 'G', '#' + frag);
  for (const p of [P, G]) await p.click('#join');
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  // With video too: it waits while the copy is made, as audio goes first.
  await unfold(P);
  await P.click('#record-video');
  await waitFor(async () => P.isChecked('#record-video'), 'video is recorded too', 10000);
  await P.click('#take-start');
  await new Promise((r) => setTimeout(r, 4000));
  await P.click('#take-stop');

  const take = () => join(callDir(LIB, 'flac-copy'), 'take01');
  const copy = () => join(take(), 'take01_G_mic.flac');
  const original = () => join(take(), 'take01_G_mic.wav');
  // The copy is in and the original is not: G's banner still says so, and its
  // list does not call the track delivered (it did, and a guest would have
  // closed the page on the original).
  await G.click('#sync-banner-show');
  const between = [];
  await waitFor(async () => {
    if (existsSync(original())) return true;
    if (!existsSync(copy())) return false;
    const banner = await G.isVisible('#sync-banner-mine');
    const rows = await G.$$eval('#your-recordings li', (ls) => ls.map((l) => l.dataset.name.replace(/^take\d+-\d+-/, '') + ' ' + l.dataset.state));
    if (!existsSync(original())) between.push((banner ? '' : 'no banner; ') + rows.join(', '));
    return false;
  }, 'the original follows the copy', 60000, 200);
  const early = between.filter((b) => b.includes('no banner') || !/(^|, )mic (waiting|uploading)/.test(b) || b.includes('-original'));
  check(between.length > 0 && early.length === 0,
    'G is told its track is still on its way until the original is in: ' + between.length + ' looks, ' + JSON.stringify([...new Set(early)]));
  await waitFor(async () => existsSync(copy()) && existsSync(original())
    && !readdirSync(take()).some((f) => f.endsWith('.obao') || f.endsWith('.journal')),
  'the host holds G\x27s FLAC copy and its original', 60000);
  const info = flacInfo(readFileSync(copy()));
  const wav = parseWav(readFileSync(original()));
  check(info && info.bits === 24 && info.frames === wav.frames && info.frames > 48000 && info.channels === wav.channels,
    'the copy is a 24-bit FLAC of the original\x27s length: ' + JSON.stringify(info) + ' vs ' + wav.frames + ' frames');
  check(statSync(copy()).mtimeMs <= statSync(original()).mtimeMs, 'the copy arrived first, then the original');
  const lines = readFileSync(join(take(), 'manifest.jsonl'), 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l));
  const offered = lines.filter((l) => l.Offered).map((l) => l.Offered.offer);
  const mine = offered.find((o) => o.name.endsWith('-original')).device;
  const kinds = lines.filter((l) => l.Offered && l.Offered.offer.device === mine).map((l) => l.Offered.offer.kind);
  check(kinds.includes('Video') && kinds.indexOf('Video') > kinds.lastIndexOf('Audio'),
    'G\x27s video is offered after its audio: ' + kinds.join(' '));
  const ALIGNED = join(take(), 'aligned');
  await waitFor(async () => existsSync(join(ALIGNED, 'take01_G_mic.aligned.flac')) && !existsSync(join(ALIGNED, 'take01_G_mic.aligned.wav')),
    'G\x27s aligned track is a FLAC', 60000);
  // The summary is written last, after the aligned files: until the
  // re-alignment from the original finishes, the one on disk can be the
  // copy's. Wait for the take to settle, then say what it holds.
  const summaryOf = () => {
    try {
      return JSON.parse(readFileSync(join(ALIGNED, 'take01_alignment.json'), 'utf8'));
    } catch {
      return null;
    }
  };
  const gTracks = (s) => (s ? s.tracks.filter((t) => t.who === 'G') : []);
  const summary = await waitFor(async () => {
    const s = summaryOf();
    return gTracks(s).length === 1 && gTracks(s)[0].aligned.endsWith('.aligned.flac') ? s : null;
  }, 'the summary lists G once', 30000).catch(() => summaryOf());
  check(gTracks(summary).length === 1 && gTracks(summary)[0].aligned.endsWith('.aligned.flac'),
    'G is one aligned track: ' + JSON.stringify(gTracks(summary)));
  const left = await waitFor(async () => {
    const names = await opfsNames(G);
    return names.length === 0 ? names : null;
  }, 'G\x27s store is empty once the original is delivered', 30000).catch(async () => opfsNames(G));
  check(Array.isArray(left) && left.length === 0, 'nothing of the take is left on G: ' + JSON.stringify(left));
  await slowCopy(P, G, () => join(callDir(LIB, 'flac-copy'), 'take02'));
  console.log('flaccopy: copy ' + statSync(copy()).size + ' bytes, original ' + statSync(original()).size + ' bytes');
}

/// A long recording on a slow machine takes minutes to copy: its WAV goes
/// after the 15 s grace all the same (cast-kx49), and the copy being made
/// when the host has the WAV is dropped, leaving nothing behind. The worker's
/// 0 ms timers, which only the copy waits on, stand still for the slow machine.
async function slowCopy(P, G, take) {
  const inWorkers = (fn) => Promise.all(G.workers().map((w) => w.evaluate(fn).catch(() => null)));
  await inWorkers(() => {
    const real = self.setTimeout.bind(self);
    self.__held = [];
    self.setTimeout = (f, ms, ...rest) => (self.__held && ms === 0 ? self.__held.push(f) : real(f, ms, ...rest));
  });
  await P.click('#record-video');
  await P.click('#take-start');
  await new Promise((r) => setTimeout(r, 3000));
  await P.click('#take-stop');
  await waitFor(async () => existsSync(join(take(), 'take02_G_mic.wav')), 'the WAV arrives while its copy is still being made', 45000);
  const held = await inWorkers(() => (self.__held || []).length);
  check(held.some((n) => n > 0) && !existsSync(join(take(), 'take02_G_mic.flac')), 'the copy was still being made: ' + JSON.stringify(held));
  await inWorkers(() => {
    const waiting = self.__held || [];
    self.__held = null;
    for (const f of waiting) f();
  });
  const left = await waitFor(async () => ((await opfsNames(G)).length === 0 ? [] : null), 'G\x27s store is empty again', 30000)
    .catch(async () => opfsNames(G));
  check(left.length === 0, 'the copy nobody needs any more leaves nothing on G: ' + JSON.stringify(left));
}
