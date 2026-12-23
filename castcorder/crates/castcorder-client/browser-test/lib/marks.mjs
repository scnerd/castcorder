import { readdirSync, readFileSync, existsSync } from 'node:fs';
import { join } from 'node:path';
import { text, waitFor, check, sleep } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// Marks during a take: a producer presses M or the dock's button, names the
// mark or not, and finds it in the files an editor opens. Letters typed into
// a text box mark nothing, and a guest has no button.
export async function markChecks() {
  const { HTTP, LIB, link } = await ownHost('marks', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const P = await openGuest('MP', [], HTTP, undefined, 'Pat', '&room=marks');
  const G = await openGuest('MG', [], base, undefined, 'Gus', '#' + frag);
  for (const p of [P, G]) await p.click('#join');
  for (const p of [P, G]) await waitFor(async () => (await text(p, '#participant')).length > 0, 'marks: joined', 40000);
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  const said = () => P.locator('#mark-said').innerText({ timeout: 300 }).catch(() => '');
  const says = (re, what) => waitFor(async () => re.test(await said()), what, 8000).catch(() => false);

  await P.keyboard.press('m');
  check(!(await P.locator('#mark').isVisible()), 'nothing to mark before a take');
  await P.click('#take-start');
  await P.locator('#mark').waitFor({ state: 'visible', timeout: 10000 });
  await sleep(2000);
  await P.keyboard.press('m');
  check(await says(/^Marked 0:0\d$/, 'M marks'), 'M marks the moment: ' + await said());
  await P.keyboard.press('1');
  check(await says(/^Retake at 0:0\d$/, '1 names it'), '1 names it: ' + await said());
  await waitFor(async () => !(await said()), 'the sheet goes by itself', 5000);

  await P.click('#mark');
  await says(/^Marked/, 'the button marks');
  await P.fill('#mark-name', 'mmm, best m1 yet');
  await P.press('#mark-name', 'Enter');
  check(await says(/^mmm, best m1 yet at/, 'a typed name'), 'a typed name is kept, and its letters mark nothing: ' + await said());
  await waitFor(async () => !(await said()), 'the sheet goes', 5000);

  await P.keyboard.press('m');
  await says(/^Marked/, 'a third mark');
  await P.click('#mark-undo');
  await waitFor(async () => !(await said()), 'Undo closes the sheet', 3000);
  await P.keyboard.press('m');
  await says(/^Marked/, 'a fourth mark');
  check((await G.locator('#mark').count()) === 0, 'a guest has no Mark button');
  await G.keyboard.press('m');
  await sleep(1500);
  await P.click('#take-stop');

  // Its name can wait until the take is over.
  if (!(await P.locator('#marks').isVisible())) await P.click('#open-recordings');
  const rows = () => P.locator('#marks .mark-row').count();
  check(await waitFor(async () => (await rows()) === 3, 'three marks', 10000).catch(() => false), 'Recordings lists the three marks left: ' + await rows());
  const last = P.locator('#marks .mark-row').last().locator('input');
  check((await last.getAttribute('placeholder')) === 'Mark 4', 'the unnamed one goes by its number');
  await last.fill('Cut the cough');
  await last.press('Enter');

  const call = join(LIB, 'marks', readdirSync(join(LIB, 'marks')).find((d) => /^\d{4}-/.test(d)));
  const file = join(call, 'take01', 'aligned', 'take01_markers.txt');
  const labels = () => existsSync(file) ? readFileSync(file, 'utf8').split('\n').filter(Boolean).map((l) => l.split('\t')) : [];
  const want = ['Retake', 'mmm, best m1 yet', 'Cut the cough'];
  const marked = () => labels().filter((l) => want.includes(l[2]));
  check(await waitFor(() => marked().length === 3, 'the labels file has the marks', 60000).catch(() => false),
    'the Audacity labels have every mark by name: ' + JSON.stringify(labels()));
  check(Number(marked()[0]?.[0]) > 1.5 && Number(marked()[0]?.[0]) < 8, 'at the moment it was dropped');
}
