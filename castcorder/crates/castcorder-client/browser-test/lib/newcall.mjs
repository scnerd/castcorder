import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { text, waitFor, check, sleep, unfold, callDirs } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// "Start new call" (walkthrough, 2026-12-23): while anyone's recordings were
// still being sent the host refused it, and no page said so: the button did
// nothing. Now what is on its way goes on into the call it was recorded in,
// and whatever the host does refuse is said in the call.
export async function newCallChecks() {
  const { HTTP, link, LIB } = await ownHost('newcall', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const P = await openGuest('NP', [], HTTP, undefined, 'Pat', '&room=newcall');
  const G = await openGuest('NG', [], base, undefined, 'Gus', '#' + frag);
  for (const p of [P, G]) await p.click('#join');
  for (const p of [P, G]) await waitFor(async () => (await text(p, '#participant')).length > 0, 'newcall: joined', 40000);
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await G.click('#open-chat');
  await G.fill('#chat-input', 'said in the first call');
  await G.press('#chat-input', 'Enter');
  const said = () => G.locator('#chat-lines').innerText({ timeout: 300 }).catch(() => '');
  await waitFor(async () => (await said()).includes('first call'), 'the message shows', 8000);

  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#track-rollup').catch(() => '')) === '2 of 2 recording', 'both record', 20000);
  if (!(await P.isVisible('#room-settings'))) await P.click('#open-people');
  await unfold(P);
  await P.click('#new-call');
  const why = await waitFor(async () => P.locator('#refused').innerText({ timeout: 300 }).catch(() => null), 'the refusal is said', 5000).catch(() => '');
  check(/stop take 1 first/.test(why), 'what the host refuses is said in the call: ' + why);

  await G.evaluate(() => { window.__castcorderHoldUpload = true; });
  await sleep(1500);
  await P.click('#take-stop');
  await waitFor(async () => G.isVisible('#sync-banner'), 'G still has its track', 15000);
  await waitFor(async () => { await P.click('#new-call'); await sleep(700); return (await P.locator('#calls .call-row').count()) === 2; }, 'a new call opens', 10000).catch(() => {});
  check((await P.locator('#calls .call-row').count()) === 2 && !(await P.isVisible('#refused')),
    'a new call starts while a guest still has recordings to send');
  await waitFor(async () => !(await said()).includes('first call'), 'the new call has its own chat', 5000);
  await G.evaluate(() => { window.__castcorderHoldUpload = false; });
  await waitFor(async () => !(await G.isVisible('#sync-banner')), 'G\x27s track is delivered', 60000);
  const [first] = callDirs(LIB, 'newcall');
  await waitFor(() => existsSync(join(first, 'take01', 'take01_Gus_mic.wav')), 'it is in the call it was recorded in', 10000);
  check(true, 'and they arrive in the call they were recorded in');
  await P.locator('#calls .continue-call').first().click();
  const back = await waitFor(async () => (await said()).includes('first call'), 'its chat is back', 8000).catch(() => false);
  check(back, 'continuing the first call brings its chat back');
}
