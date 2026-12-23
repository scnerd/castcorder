// Files not yet with the host are shown in the main call view, not only in
// the Recordings panel (David, 2026-12-16): a guest sees how many of their
// own recordings the host does not hold yet, a producer also sees whose
// files are still to arrive, and "Show files" opens the list of each one.
//
// Here G, a guest, holds its uploads (the tests' hook) over a take. While
// held, G's banner counts its unsent files and P's banner names G. Once G
// lets go, both banners clear as the files land.
import { spawn } from 'node:child_process';
import { join } from 'node:path';
import { rmSync } from 'node:fs';
import { ctx } from './ctx.mjs';
import { sleep, waitFor, text, check, unfold, withLan } from './helpers.mjs';
import { openGuest } from './guest.mjs';

const shown = (p, sel) => p.evaluate((s) => {
  const e = document.querySelector(s);
  return !!e && !e.hidden && e.offsetParent !== null;
}, sel);

export async function syncBannerChecks() {
  const { MODE, exe, dist, RESULTS } = ctx;
  const ROOM = 'sync-banner';
  const LIB = join(RESULTS, 'library-syncbanner-' + MODE);
  rmSync(LIB, { recursive: true, force: true });
  ctx.host19 = spawn(exe, ['--dist', dist, '--library', LIB, '--room', ROOM, '--bind', '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0', '--open'], { stdio: ['ignore', 'pipe', 'pipe'] });
  ctx.host19Log = '';
  ctx.host19.stderr.on('data', (d) => { ctx.host19Log += d.toString(); });
  const [HTTP, HTTPS] = await new Promise((resolve, reject) => {
    let buf = '';
    const t = setTimeout(() => reject(new Error('sync-banner host did not print HOST_READY')), 20000);
    ctx.host19.stdout.on('data', (d) => {
      buf += d.toString();
      const m = buf.match(/HOST_READY http=(\S+) https=(\S+)/);
      if (m) { clearTimeout(t); resolve([m[1], m[2]]); }
    });
  });
  const P = await openGuest('P', [], HTTP);
  const G = await openGuest('G', [], withLan(HTTPS, LIB, ROOM), undefined, 'Gil');
  for (const p of [P, G]) await p.click('#join');
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await waitFor(async () => (await text(G, '#participant')).length > 0, 'G joined', 30000);
  check(!(await shown(G, '#sync-banner')) && !(await shown(P, '#sync-banner')), 'sync banner: nothing owed, no banner');

  await unfold(P); await P.click('#record-video');
  await waitFor(async () => P.isChecked('#record-video'), 'the take will record video', 10000);
  await G.evaluate(() => { window.__castcorderHoldUpload = true; });
  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#take-status')).startsWith('recording'), 'the take records', 15000);
  await sleep(3000);
  check(!(await shown(G, '#sync-banner')), 'sync banner: a track still recording is not owed yet');
  await P.click('#take-stop');
  await waitFor(async () => (await text(P, '#take-status')).startsWith('idle'), 'the take stopped', 10000);

  const mine = await waitFor(async () => ((await shown(G, '#sync-banner-mine')) ? text(G, '#sync-banner-mine') : null),
    'sync banner: the guest sees its unsent recordings in the call view', 20000);
  check(/^\d+ of your recordings (is|are) not with the host yet/.test(mine) && mine.includes('Keep Castcorder open'),
    'sync banner: the guest is told how many of its recordings the host does not have: ' + mine);
  const others = await waitFor(async () => ((await shown(P, '#sync-banner-others')) ? text(P, '#sync-banner-others') : null),
    'sync banner: the producer sees whose files are still to arrive', 20000);
  check(others.startsWith('Still to arrive at the host: Gil, '),
    'sync banner: the producer is told Gil\x27s files are still to arrive: ' + others);
  await G.click('#sync-banner-show');
  const rows = await waitFor(async () => {
    const r = await G.locator('#your-recordings li').evaluateAll((ls) => ls.map((l) => l.dataset.state));
    return r.length > 0 && (await shown(G, '#your-recordings')) ? r : null;
  }, 'sync banner: Show files lists each of the guest\x27s files', 10000);
  check(rows.every((s) => s === 'waiting' || s === 'uploading'), 'sync banner: each file says where it stands: ' + rows.join(' '));

  const cam = await waitFor(async () => G.locator(`#your-recordings li[data-name$="-cam"]`).innerText({ timeout: 300 }).catch(() => null), 'the camera is listed', 5000).catch(() => null);
  check(/^Take 1, camera: /.test(cam || '') && /^2 of your/.test(await text(G, '#sync-banner-mine')),
    'sync banner: the guest\x27s camera is listed and counted before it is sent: ' + cam);

  await G.evaluate(() => { window.__castcorderHoldUpload = false; });
  await waitFor(async () => !(await shown(G, '#sync-banner')), 'sync banner: the guest\x27s banner clears once the host has everything', 60000);
  await waitFor(async () => !(await shown(P, '#sync-banner')), 'sync banner: the producer\x27s banner clears too', 30000);
  check(true, 'sync banner: both banners clear once the files land');
  for (const p of [P, G]) await p.click('#leave');
}
