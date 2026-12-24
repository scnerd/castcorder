import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { text, waitFor, check } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// Someone who drops out mid-take and stays away has offered the host nothing
// (walkthrough, 2026-12-23): the take looked complete with one person fewer,
// in the call, on the rooms page and in the folder an editor opens.
export async function missingChecks() {
  const { HTTP, link } = await ownHost('missing', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const P = await openGuest('MP', [], HTTP, undefined, 'Pat', '&room=missing');
  const rooms = async () => (await (await fetch(HTTP + '/rooms', { headers: { 'X-Castcorder-Native': '1' } })).json()).rooms.find((r) => r.name === 'missing');
  const G = await openGuest('MG', [], base, undefined, 'Gus', '#' + frag);
  for (const p of [P, G]) await p.click('#join');
  for (const p of [P, G]) await waitFor(async () => (await text(p, '#participant')).length > 0, 'missing: joined', 40000);
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#track-rollup').catch(() => '')) === '2 of 2 recording', 'both record', 20000);
  const guest = G.context();
  await guest.newPage(); // keep the browser, as a person who closes one tab
  await G.close();
  await waitFor(async () => (await P.locator('#dropouts').count()) > 0, 'P is told', 40000);
  await P.click('#take-stop');

  await P.click('#open-recordings');
  const gus = P.locator('.take[data-take="1"] .take-person[data-participant="Gus"]');
  const away = await waitFor(async () => (await gus.getAttribute('data-state').catch(() => '')) === 'offline', 'Gus is listed', 20000).catch(() => false);
  check(away, 'the Recordings panel lists who dropped out, as offline');
  if (!away) return;
  await waitFor(async () => (await text(P, '#sync-banner-others')).includes('Gus, 1 recording, device offline'), 'the banner names Gus', 10000);
  check((await P.locator('.take[data-take="1"] .take-line').innerText()).includes('waiting for Gus'), 'the take says whom it waits for');

  // The folder an editor opens says so too.
  const folder = await text(P, '#recordings-folder');
  const note = join(folder, 'take01', 'aligned', 'STILL ARRIVING.txt');
  await waitFor(() => existsSync(note), 'the note in the aligned folder', 40000);
  check(/\n {2}Gus\n/.test(readFileSync(note, 'utf8')), 'a note in the aligned folder names Gus');

  await P.click('#leave');
  await P.waitForSelector('#left-others', { state: 'visible', timeout: 10000 });
  check((await text(P, '#left-others')).includes('from Gus'), 'You left names whose recordings are missing');
  await P.click('#left-home');
  const card = P.locator('.room-card[data-room="missing"]');
  const row = card.locator('.incoming-track[data-state="offline"]');
  await row.first().waitFor({ timeout: 15000 });
  check(/nothing sent yet/.test(await row.first().innerText()), 'the rooms page lists it');
  check(/^\w{3}, \w{3} \d+, \d\d:\d\d - take 1 - Gus$/.test(await row.first().locator('.incoming-who').innerText()), 'by day and time: ' + await row.first().locator('.incoming-who').innerText());
  check((await card.locator('.incoming-ask').innerText()).startsWith('Ask Gus to open'), 'and says what to do');

  // In another call the host sees what this one still owes (cast-avuu), and
  // only the host's machine is told.
  await fetch(HTTP + '/rooms', { method: 'POST', headers: { 'X-Castcorder-Native': '1' }, body: JSON.stringify({ name: 'missing-next' }) });
  await P.goto(HTTP + '/?room=missing-next');
  await P.click('#join');
  await P.click('#open-recordings');
  const owed = P.locator('#earlier-calls li');
  await owed.first().waitFor({ timeout: 40000 });
  const line = await owed.first().innerText();
  check((await owed.count()) === 1 && /take 1: Gus: nothing sent yet/.test(line), 'the next call lists what the last one owes: ' + line);
  await P.click('#leave');
  await P.waitForSelector('#left-home', { state: 'visible', timeout: 10000 });
  await P.click('#left-home');
  await card.waitFor({ timeout: 15000 });

  // Gus opens the link again and does not join: it arrives by itself.
  const back = await guest.newPage();
  await back.goto(base + '/#' + frag);
  await waitFor(async () => (await rooms()).incoming.length === 0, "Gus's track arrives", 60000);
  await waitFor(() => !existsSync(note), 'the note goes', 40000);
  check(existsSync(join(folder, 'take01', 'aligned')), 'the note goes once everyone is in');
  await waitFor(async () => (await card.locator('.incoming-track').count()) === 0, 'the rooms page is clear', 10000);
  await card.locator('summary', { hasText: 'Calls (' }).click();
  await waitFor(async () => (await card.locator('.call-state').first().innerText()) === 'All recordings here', 'the call says it is complete', 20000);

  // A take whose person will never be back: stop waiting for it.
  await back.fill('#name', 'Gus').catch(() => {});
  await back.click('#join');
  await P.goto(HTTP + '/?room=missing');
  await P.click('#join');
  await waitFor(async () => P.isEnabled('#take-start'), 'P is back', 30000);
  await waitFor(async () => (await text(back, '#participant')).length > 0, 'Gus is back', 40000);
  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#track-rollup').catch(() => '')) === '2 of 2 recording', 'both record again', 20000);
  await guest.close();
  await waitFor(async () => (await P.locator('#dropouts').count()) > 0, 'P is told again', 40000);
  await P.click('#take-stop');
  await P.goto(HTTP + '/');
  // Pat's own track is on the list too for a moment, until this page connects.
  await card.locator('.incoming-track', { hasText: 'Gus' }).locator('.stop-waiting').first().click({ timeout: 20000 });
  await waitFor(async () => (await rooms()).incoming.every((t) => t.participant !== 'Gus'), 'nobody waits for Gus', 10000);
  check(true, 'Stop waiting takes it off the list');
}
