// WAV copies (cast-yztg): every track is also saved as FLAC. Whether its WAV
// stays is the host's choice: a default in Settings ("Keep WAV copies",
// saved as storage.json in the recordings folder) that a room may override
// (the room's "WAV copies" in People and settings, saved in its room.json).
// Host-side storage only: what guests send does not change.
//
// Here the default stays "keep" (turned off and on again, surviving a
// reload), and the room says "Delete once the FLAC matches". A browser
// guest records a take there. Chromium's fake microphones give float
// samples between 24-bit steps (even when fed a 16-bit file), which no FLAC
// holds exactly: the WAV must stay, aligned, and the host says why. That a
// WAV whose FLAC does match is deleted (and only then, and only once its
// manifest item is verified) is castcorder-host's local::tests, on real
// files.
import { spawn } from 'node:child_process';
import { join } from 'node:path';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { ctx } from './ctx.mjs';
import { waitFor, check, callDir, sleep } from './helpers.mjs';
import { openGuest } from './guest.mjs';

export async function keepWavChecks() {
  const { MODE, exe, dist, RESULTS } = ctx;
  const ROOM = 'keep-wav';
  const LIB = join(RESULTS, 'library-keepwav-' + MODE);
  rmSync(LIB, { recursive: true, force: true });
  mkdirSync(RESULTS, { recursive: true });
  ctx.host17 = spawn(exe, ['--dist', dist, '--library', LIB, '--room', ROOM, '--bind', '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0', '--open'], { stdio: ['ignore', 'pipe', 'pipe'] });
  ctx.host17Log = '';
  ctx.host17.stderr.on('data', (d) => { ctx.host17Log += d.toString(); });
  const [HTTP] = await new Promise((resolve, reject) => {
    let buf = '';
    const t = setTimeout(() => reject(new Error('keep-wav host did not print HOST_READY')), 20000);
    ctx.host17.stdout.on('data', (d) => {
      buf += d.toString();
      const m = buf.match(/HOST_READY http=(\S+) https=(\S+)/);
      if (m) { clearTimeout(t); resolve([m[1], m[2]]); }
    });
  });
  const P = await openGuest('P', [], HTTP);

  // Settings: the host's default, kept by default, saved with the library.
  const home = await P.context().newPage();
  await home.goto(HTTP + '/');
  await home.click('#nav-settings');
  const box = home.locator('#keep-wav');
  await waitFor(async () => (await box.count()) === 1, 'Settings offers Keep WAV copies', 10000);
  check(await box.isChecked(), 'WAV copies are kept by default');
  // Updates: the installed version is always shown, even where there are no
  // update choices (this plain host updates nothing).
  const person = await home.evaluate(() => fetch('/person', { headers: { 'X-Castcorder-Native': '1' } }).then((r) => r.json()));
  const shown = home.locator('#app-version');
  await waitFor(async () => (await shown.count()) === 1, 'Settings shows the installed version', 10000);
  check(!!person.version && (await shown.getAttribute('title')) === person.version
    && (await shown.textContent()).startsWith(person.version.split('-')[0]),
    'Settings shows the installed version: ' + person.version);
  const stored = () => {
    try {
      return JSON.parse(readFileSync(join(LIB, 'storage.json'), 'utf8')).keep_wav;
    } catch {
      return undefined;
    }
  };
  // Drawn as a toggle switch, announced as one, and worked from the keyboard.
  check((await box.getAttribute('role')) === 'switch', 'Keep WAV copies is a switch');
  check(await box.evaluate((e) => getComputedStyle(e).appearance === 'none' && e.getBoundingClientRect().width > e.getBoundingClientRect().height),
    'the switch is drawn as a track, not a checkbox');
  await box.focus();
  await home.keyboard.press('Space');
  await waitFor(async () => stored() === false, 'turning it off is saved in the recordings folder', 10000);
  await home.reload();
  await home.click('#nav-settings');
  await waitFor(async () => (await home.locator('#keep-wav').count()) === 1, 'Settings shown again', 10000);
  check(!(await home.locator('#keep-wav').isChecked()), 'the default survives a reload');
  await home.locator('#keep-wav').check();
  await waitFor(async () => stored() === true, 'turned back on, saved', 10000);
  check(true, 'the host\x27s WAV default is a setting that survives a reload');

  // The room overrides it: delete once the FLAC matches.
  await home.goto(HTTP + '/');
  const card = home.locator('#rooms li[data-room="' + ROOM + '"]');
  await waitFor(async () => (await card.count()) === 1, 'the home lists the room', 15000);
  await card.locator('.room-menu summary').click();
  await card.locator('.room-people-toggle').click();
  const pick = card.locator('.room-keep-wav');
  check((await pick.inputValue()) === '', 'a room follows Settings until told otherwise');
  await pick.selectOption('drop');
  const roomJson = () => {
    try {
      return JSON.parse(readFileSync(join(LIB, ROOM, 'room.json'), 'utf8'));
    } catch {
      return {};
    }
  };
  await waitFor(async () => roomJson().keep_wav === false, 'the room\x27s choice is saved in its room.json', 10000);
  await home.reload();
  await waitFor(async () => (await card.count()) === 1, 'the home lists the room again', 15000);
  check((await card.locator('.room-keep-wav').inputValue()) === 'drop', 'the room\x27s choice survives a reload');
  await home.close();

  // A take in that room: P's float WAV cannot be FLAC exactly, so it gets a
  // lossy FLAC (cast-fnl) and, the room deleting WAVs, the WAV goes once it
  // matches; the take still aligns.
  await P.click('#join');
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  await sleep(4000);
  await P.click('#take-stop');
  const take = () => join(callDir(LIB, ROOM), 'take01');
  const files = () => (existsSync(take()) ? readdirSync(take()) : []);
  await waitFor(async () => /WAV deleted/.test(ctx.host17Log) && ['wav', 'flac'].some((x) => existsSync(join(take(), 'aligned', 'take01_P_mic.aligned.' + x))),
    'the host made P\x27s lossy FLAC, dropped the WAV and aligned the take', 90000);
  await sleep(1000);
  check(files().includes('take01_P_mic.lossy.flac') && !files().includes('take01_P_mic.wav') && !files().includes('take01_P_mic.flac'),
    'a float WAV with no exact FLAC becomes a lossy FLAC, and in a room that deletes WAVs the WAV goes: ' + files().join(' '));
}
