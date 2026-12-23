import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { text, waitFor, check, callDirs } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// Two rooms on one host (walkthrough, 2026-12-23): one call runs at a time,
// so a guest who stayed on in the first room blocked the second, and the
// host's own page said "Waiting for a producer to let you in". Now it says
// which room is still live and who is in it, and a producer can end a call
// for everyone.
export async function endCallChecks() {
  const { HTTP, link, LIB } = await ownHost('endcall', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const made = await fetch(HTTP + '/rooms', {
    method: 'POST', headers: { 'X-Castcorder-Native': '1' }, body: JSON.stringify({ name: 'Second show' }),
  });
  check(made.ok, 'a second room');

  const P = await openGuest('EP', [], HTTP, undefined, 'Pat', '&room=endcall');
  const G = await openGuest('EG', [], base, undefined, 'Gus', '#' + frag);
  for (const p of [P, G]) await p.click('#join');
  for (const p of [P, G]) await waitFor(async () => (await text(p, '#participant')).length > 0, 'endcall: joined', 40000);

  // Pat leaves for the other room; Gus lingers.
  await P.click('#leave');
  await waitFor(async () => P.isVisible('#left-call'), 'P left', 10000);
  const home = await openGuest('EH', [], HTTP, undefined, 'Pat');
  await home.goto(HTTP + '/');
  const card = home.locator('#rooms li[data-room="endcall"]');
  const line = await waitFor(async () => /Live now: Gus is in the call/.test(await card.innerText({ timeout: 300 }).catch(() => '')),
    'the home names who is in', 15000).catch(() => false);
  check(line, 'the rooms page says who is in the live call');
  const second = await openGuest('ES', [], HTTP, undefined, 'Pat', '&room=Second-show');
  await second.click('#join');
  const busy = await waitFor(async () => second.locator('#busy-elsewhere').innerText({ timeout: 300 }).catch(() => null),
    'the second room says why it waits', 20000).catch(() => '');
  check(/endcall is still live: Gus is in it/.test(busy), 'the host reads which room is live and who is in it: ' + busy);
  check(!/Waiting for a producer/.test(await second.locator('body').innerText()), 'and not that a producer is missing');
  await second.click('#end-call');
  await second.click('#end-call-confirm');
  await waitFor(async () => (await text(second, '#state')) === 'connected', 'the second room opens', 20000);
  check(true, 'ending the first call lets the host into the second');
  await waitFor(async () => G.isVisible('#left-ended'), 'G is told', 10000);
  check(/ended the call for everyone/.test(await text(G, '#left-ended')), 'the guest reads that the call was ended, and is not reconnecting');

  // Gus tries the first room again: the host is busy, not missing a producer.
  await G.click('#join');
  await waitFor(async () => /The host is in another call right now/.test(await G.locator('body').innerText()), 'G reads why it waits', 20000);
  check(!/Second/.test(await G.locator('body').innerText()), 'a guest is not told which room the host is in');

  // In the call: a producer ends it mid-take; both recordings arrive.
  if (!(await second.isVisible('#room-settings'))) await second.click('#open-people');
  await second.click('#end-call');
  await second.click('#end-call-confirm');
  await waitFor(async () => second.isVisible('#left-ended'), 'P left too', 10000);
  check((await text(second, '#left-ended')) === 'You ended the call for everyone.', 'who ended it reads so');
  await waitFor(async () => (await text(G, '#state')) === 'connected', 'G gets into the first room', 20000);
  await P.click('#join');
  await waitFor(async () => P.isEnabled('#take-start'), 'P is back in the first room', 30000);
  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#track-rollup').catch(() => '')) === '2 of 2 recording', 'both record', 20000);
  if (!(await P.isVisible('#room-settings'))) await P.click('#open-people');
  await P.click('#end-call');
  check(/Take 1 stops/.test(await P.locator('.end-call-ask').innerText()), 'the question says the take stops');
  await P.click('#end-call-confirm');
  for (const p of [P, G]) await waitFor(async () => p.isVisible('#left-ended'), 'both left', 10000);
  const [dir] = callDirs(LIB, 'endcall');
  for (const who of ['Pat', 'Gus']) {
    await waitFor(() => existsSync(join(dir, 'take01', 'take01_' + who + '_mic.wav')), who + '\x27s track arrives', 60000);
  }
  check(true, 'both recordings of the take it stopped arrive');
}
