// App guests' FLAC copies (cast-4yhj): a guest whose page is an app guest's
// call window (here `?flacCopies=1`, the stand-in for the app's bridge)
// sends each audio track first as a 24-bit FLAC copy, every sample the
// float WAV's to the nearest 24-bit step, then the WAV itself as
// `<track>-original`. The host aligns from the copy as soon as it is in,
// then again from the original once that arrives, still one track; and the
// guest's store is empty once the original is delivered.
import { spawn } from 'node:child_process';
import { join } from 'node:path';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync } from 'node:fs';
import { parseWav } from '../analyze.mjs';
import { ctx } from './ctx.mjs';
import { waitFor, check, opfsNames, callDir, withLan, flacInfo } from './helpers.mjs';
import { openGuest } from './guest.mjs';

export async function flacCopyChecks() {
  const { MODE, exe, dist, RESULTS } = ctx;
  const LIB = join(RESULTS, 'library-flaccopy-' + MODE);
  rmSync(LIB, { recursive: true, force: true });
  mkdirSync(RESULTS, { recursive: true });
  ctx.host14 = spawn(exe, ['--dist', dist, '--library', LIB, '--room', 'flac-copy', '--bind', '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0', '--open'], { stdio: ['ignore', 'pipe', 'pipe'] });
  ctx.host14Log = '';
  ctx.host14.stderr.on('data', (d) => { ctx.host14Log += d.toString(); });
  const [HTTP, HTTPS] = await new Promise((resolve, reject) => {
    let buf = '';
    const t = setTimeout(() => reject(new Error('flac-copy host did not print HOST_READY')), 20000);
    ctx.host14.stdout.on('data', (d) => {
      buf += d.toString();
      const m = buf.match(/HOST_READY http=(\S+) https=(\S+)/);
      if (m) { clearTimeout(t); resolve([m[1], m[2]]); }
    });
  });
  const P = await openGuest('P', [], HTTP);
  const G = await openGuest('G', [], withLan(HTTPS, LIB, 'flac-copy'), undefined, 'G', '&flacCopies=1');
  for (const p of [P, G]) await p.click('#join');
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  await new Promise((r) => setTimeout(r, 4000));
  await P.click('#take-stop');

  const take = () => join(callDir(LIB, 'flac-copy'), 'take01');
  const copy = () => join(take(), 'take01_G_mic.flac');
  const original = () => join(take(), 'take01_G_mic.wav');
  await waitFor(async () => existsSync(copy()) && existsSync(original())
    && !readdirSync(take()).some((f) => f.endsWith('.obao') || f.endsWith('.journal')),
  'the host holds G\x27s FLAC copy and its original', 60000);
  const info = flacInfo(readFileSync(copy()));
  const wav = parseWav(readFileSync(original()));
  check(info && info.bits === 24 && info.frames === wav.frames && info.frames > 48000 && info.channels === wav.channels,
    'the copy is a 24-bit FLAC of the original\x27s length: ' + JSON.stringify(info) + ' vs ' + wav.frames + ' frames');
  check(statSync(copy()).mtimeMs <= statSync(original()).mtimeMs, 'the copy arrived first, then the original');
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
  console.log('flaccopy: copy ' + statSync(copy()).size + ' bytes, original ' + statSync(original()).size + ' bytes');
}
