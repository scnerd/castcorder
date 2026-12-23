import { join } from 'node:path';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { text, waitFor, check, sleep } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// A guest whose device runs out of storage during a take (walkthrough,
// 2026-12-23): every tile went on saying "Recording" while nothing was
// written, and afterwards not even the part before it reached the host.
// Chromium only: the browser's own quota is lowered to what is used already.
export async function storageFullChecks() {
  const { HTTP, link } = await ownHost('storagefull', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const P = await openGuest('FP', [], HTTP, undefined, 'Pat', '&room=storagefull');
  const G = await openGuest('FG', [], base, undefined, 'Gus', '#' + frag);
  for (const p of [P, G]) await p.click('#join');
  for (const p of [P, G]) await waitFor(async () => (await text(p, '#participant')).length > 0, 'storagefull: joined', 40000);
  const rollup = () => text(P, '#track-rollup').catch(() => '');
  const banner = () => G.locator('#storage-full').innerText({ timeout: 300 }).catch(() => '');
  const cdp = await G.context().newCDPSession(G);
  const origin = new URL(G.url()).origin;
  const fill = async () => {
    const { usage } = await cdp.send('Storage.getUsageAndQuota', { origin });
    await cdp.send('Storage.overrideQuotaForOrigin', { origin, quotaSize: usage + 100000 });
  };
  const empty = () => cdp.send('Storage.overrideQuotaForOrigin', { origin });

  // Take 1: full for some seconds, then there is room again.
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  await waitFor(async () => (await rollup()) === '2 of 2 recording', 'both record', 20000);
  await sleep(2000);
  await fill();
  const told = await waitFor(async () => (await rollup()) === '1 of 2 recording, 1 out of storage', 'the producer is told', 15000).catch(() => false);
  check(told, 'the producer sees that a guest\x27s recording is not being saved: ' + await rollup());
  check((await P.locator('.tile-track[data-state="not-saved"]').innerText().catch(() => '')).includes('storage full'), 'on that guest\x27s tile');
  check(/is not being saved/.test(await banner()), 'the guest is told: ' + await banner());
  await sleep(2000);
  await empty();
  const back = await waitFor(async () => (await rollup()) === '2 of 2 recording', 'it is saved again', 15000).catch(() => false);
  check(back, 'with room again it is saved again, by itself: ' + await rollup());
  check(/ran out of storage/.test(await banner()), 'the guest still reads that a part is missing: ' + await banner());
  await sleep(1500);
  await P.click('#take-stop');
  await P.click('#open-recordings');
  const folder = await waitFor(async () => (await text(P, '#recordings-folder').catch(() => '')) || null, 'the folder is shown', 10000);
  const saved = (n) => waitFor(async () => (await P.locator(`.take[data-take="${n}"] .take-person[data-participant="Gus"]`).getAttribute('data-state', { timeout: 300 }).catch(() => '')) === 'saved', `take ${n} arrives`, 40000).catch(() => false);
  // The WAV as it is on the host: seconds, and the longest silence in it.
  const wav = async (n) => {
    const dir = join(folder, 'take0' + n);
    const file = await waitFor(() => (existsSync(dir) ? readdirSync(dir).find((f) => /Gus.*\.wav$/.test(f)) : null), 'the WAV arrives', 40000).catch(() => null);
    if (!file) return { seconds: 0, hole: 0 };
    const b = readFileSync(join(dir, file));
    const rate = b.readUInt32LE(24), ch = b.readUInt16LE(22), step = 4 * ch;
    let run = 0, hole = 0, frames = 0;
    for (let i = 58; i + step <= b.length; i += step, frames++) {
      run = b.readFloatLE(i) === 0 ? run + 1 : 0;
      hole = Math.max(hole, run);
    }
    return { seconds: frames / rate, hole: hole / rate };
  };
  check(await saved(1), 'take 1 of that guest reaches the host');
  const one = await wav(1), pat = Number((await P.locator('.take[data-take="1"] .take-line').innerText()).match(/0:(\d\d)/)?.[1]);
  check(one.hole > 1.5 && Math.abs(one.seconds - pat) < 1.6, `what was not saved is silence, so the rest stays in time: ${JSON.stringify(one)} of ${pat} s`);

  // Take 2 ends while the device is still full: what was saved is sent.
  await G.click('#storage-full-dismiss');
  check(!(await banner()), 'the notice can be dismissed');
  await P.click('#take-start');
  await waitFor(async () => (await rollup()) === '2 of 2 recording', 'both record again', 20000);
  await sleep(3000);
  await fill();
  await waitFor(async () => (await rollup()).includes('out of storage'), 'full again', 15000).catch(() => {});
  await sleep(1500);
  await P.click('#take-stop');
  check(await saved(2), 'the part of take 2 that was saved reaches the host while the device is full');
  const two = await wav(2);
  check(two.seconds > 2 && two.hole < 0.8, 'and it is whole: ' + JSON.stringify(two));
  await empty();
}
