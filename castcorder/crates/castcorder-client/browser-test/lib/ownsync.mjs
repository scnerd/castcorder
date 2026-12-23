// The host machine's own upload goes on after its call page goes away
// (2026-12-16). On the host's desktop the host's own microphone track is
// recorded by its call page and sent to the host over loopback. David left
// the call, went back to the rooms ~1 s later, and the upload stopped with
// 217 of 1568 chunks across: the home never picked it up again. The rule
// (David): leaving a call, or a window, never affects a transfer; only the
// app (here: the host machine's pages, any of them) running matters.
//
// Here L, on the host machine, records a take, leaves mid-take with its
// upload held (the tests' hook), and goes Back to your rooms at once, which
// loads the home in place of the call page. P stops the take. The home must
// deliver L's track, verified, under its final name, with nothing .partial
// left behind.
import { spawn } from 'node:child_process';
import { join } from 'node:path';
import { existsSync, mkdirSync, readdirSync, rmSync } from 'node:fs';
import { ctx } from './ctx.mjs';
import { waitFor, check, callDir, sleep, text } from './helpers.mjs';
import { openGuest } from './guest.mjs';

export async function ownSyncChecks() {
  const { MODE, exe, dist, RESULTS } = ctx;
  const ROOM = 'own-sync';
  const LIB = join(RESULTS, 'library-ownsync-' + MODE);
  rmSync(LIB, { recursive: true, force: true });
  mkdirSync(RESULTS, { recursive: true });
  ctx.host18 = spawn(exe, ['--dist', dist, '--library', LIB, '--room', ROOM, '--bind', '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0', '--open'], { stdio: ['ignore', 'pipe', 'pipe'] });
  ctx.host18Log = '';
  ctx.host18.stderr.on('data', (d) => { ctx.host18Log += d.toString(); });
  const [HTTP] = await new Promise((resolve, reject) => {
    let buf = '';
    const t = setTimeout(() => reject(new Error('own-sync host did not print HOST_READY')), 20000);
    ctx.host18.stdout.on('data', (d) => {
      buf += d.toString();
      const m = buf.match(/HOST_READY http=(\S+) https=(\S+)/);
      if (m) { clearTimeout(t); resolve([m[1], m[2]]); }
    });
  });
  const P = await openGuest('P', [], HTTP);
  const L = await openGuest('L', [], HTTP, undefined, 'Lou');
  await P.click('#join');
  await waitFor(async () => (await text(P, '#participant')).length > 0, 'P joined', 30000);
  await L.click('#join');
  await waitFor(async () => (await text(L, '#participant')).length > 0, 'L joined', 30000);
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#take-status')).startsWith('recording'), 'the take records', 15000);
  await sleep(4000);

  // L leaves mid-take with its upload held, then goes back to the rooms.
  await L.evaluate(() => { window.__castcorderHoldSync = true; });
  await L.click('#leave');
  await L.click('#leave-recording');
  await waitFor(() => L.isVisible('#left-home'), 'L sees Back to your rooms', 10000);
  await L.click('#left-home');
  await waitFor(async () => (await L.locator('#nav-rooms').count()) === 1, 'L is on the rooms home', 15000);
  await P.click('#take-stop');
  await waitFor(async () => (await text(P, '#take-status')).startsWith('idle'), 'the take stopped', 10000);
  const take = () => join(callDir(LIB, ROOM), 'take01');
  const files = () => (existsSync(take()) ? readdirSync(take()) : []);
  // The home is a new page: the hold is gone, and the home delivers.
  const landed = await waitFor(async () => {
    const f = files();
    return f.includes('take01_Lou_mic.wav') && !f.some((x) => x.startsWith('take01_Lou_') && /\.(partial|journal|obao)$/.test(x)) ? f : null;
  }, 'the host machine\x27s home delivers L\x27s track after its call page went away', 60000)
    .catch((e) => { throw new Error(e.message + ': ' + files().join(' ') + ' | home log: ' + (ctx.logs.L || []).filter((l) => /background sync|outbox/.test(l)).slice(-8).join(' / ')); });
  check(landed.includes('take01_Lou_mic.wav'),
    'going back to the rooms right after leaving does not stop the host machine\x27s own upload: ' + landed.join(' '));
  check(/sync done: track verified and confirmed.*take01_Lou_mic\.wav|take01_Lou_mic\.wav.*sync done: track verified and confirmed/.test(ctx.host18Log),
    'L\x27s track was verified on the host');
  await P.click('#leave');
}
