import { readdirSync } from 'node:fs';
import { join } from 'node:path';
import { text, waitFor, check, sleep, callDir } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

const SECONDS = 20;

// Runs in the page: note what it says, and whether closing it would ask, at
// every change and every 50 ms. The short moments are what is tested: the
// page used to say that everything arrived while the track's FLAC copy was
// still being made, and let itself be closed then.
function watch() {
  const seen = window.__goodbye = [];
  const note = () => {
    const card = document.querySelector('#left-call');
    const words = (id) => { const e = card.querySelector(id); return e && !e.closest('[hidden]') ? e.innerText : ''; };
    // The page's own handler, asked the way the browser asks it.
    const ev = new Event('beforeunload', { cancelable: true });
    window.dispatchEvent(ev);
    const s = {
      left: !!card,
      says: card ? [words('#left-goodbye'), words('#left-files'), words('#sync-state')].filter(Boolean).join(' / ') : '',
      asks: ev.defaultPrevented,
    };
    const last = seen[seen.length - 1];
    if (!last || last.left !== s.left || last.says !== s.says || last.asks !== s.asks) seen.push({ ...s, at: Date.now() });
  };
  new MutationObserver(note).observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true });
  setInterval(note, 50);
  note();
}

// A guest who joined by link says goodbye (David, 2026-12-25: "should be hard
// to exit early and easy to know when it's ok to leave"). From the end of the
// take until the host has the whole track, closing the page asks first; the
// page says "You can close this page" only then, and keeps the screen awake
// until then.
// transfers: T13, T14
export async function goodbyeChecks() {
  const { HTTP, LIB, link } = await ownHost('goodbye', { rendezvous: true, args: ['--open'] });
  // Not the loopback address: that counts as the host machine's own page.
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const P = await openGuest('BP', [], HTTP, undefined, 'Pat', '&room=goodbye');
  // Instrumentation: the real locks this page asked for are kept.
  const locks = (c) => c.addInitScript(() => {
    const all = window.__locks = [];
    const request = WakeLock.prototype.request;
    WakeLock.prototype.request = async function (...a) {
      const s = await request.apply(this, a);
      all.push(s);
      return s;
    };
  });
  const G = await openGuest('BG', [], base, locks, 'Gus', '#' + frag);
  await G.context().grantPermissions(['microphone', 'camera', 'screen-wake-lock']);
  const held = () => G.evaluate(() => window.__locks.filter((s) => !s.released).length);
  for (const p of [P, G]) await p.click('#join');
  for (const p of [P, G]) await waitFor(async () => (await text(p, '#participant')).length > 0, 'goodbye: joined', 40000);
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#track-rollup').catch(() => '')) === '2 of 2 recording', 'both record', 20000);
  await sleep(SECONDS * 1000);

  // Still in the call, the take just stopped: a real reload asks (staying).
  await G.evaluate(() => { window.__castcorderHoldUpload = true; });
  await P.click('#take-stop');
  await waitFor(async () => !(await text(G, '#take-status').catch(() => '')).startsWith('recording'), 'the take stopped', 20000);
  await waitFor(async () => G.isVisible('#sync-banner'), 'the banner says it is not sent', 20000);
  let asked = false;
  G.once('dialog', async (d) => { asked = d.type() === 'beforeunload'; await d.dismiss(); });
  await G.evaluate(() => { location.reload(); });
  await waitFor(() => asked, 'the page asks', 5000).catch(() => {});
  check(asked, 'closing a guest page in the call asks while its recording is not sent');
  if (!asked) return;

  // A second take, alone in the outbox, left the moment it stops: the track is
  // copied and sent only after Leave, and the page is watched all along.
  await G.evaluate(() => { window.__castcorderHoldUpload = false; });
  await waitFor(async () => !(await G.isVisible('#sync-banner')), 'take 1 is delivered', 60000);
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start take 2', 30000);
  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#track-rollup').catch(() => '')) === '2 of 2 recording', 'both record take 2', 20000);
  await sleep(SECONDS * 1000);
  await P.click('#take-stop');
  await G.evaluate(watch);
  const locksInCall = await G.evaluate(() => window.__locks.length);
  await G.click('#leave');
  await G.waitForSelector('#left-call', { state: 'visible', timeout: 10000 });
  const lockedWhileSending = await waitFor(async () => (await G.evaluate(() => window.__locks.length)) > locksInCall && (await held()) === 1, 'the screen is kept awake', 15000).catch(() => false);
  await waitFor(async () => (await text(G, '#left-call')).includes('You can close this page'), 'the page says they can go', 90000).catch(() => {});
  const arrived = () => {
    const dir = join(callDir(LIB, 'goodbye'), 'take02');
    return readdirSync(dir).filter((f) => f.endsWith('_mic.wav')).length === 2
      && !readdirSync(dir).some((f) => f.endsWith('.partial'));
  };
  check(arrived(), 'the page says they can go once both takes are whole on the host');
  await sleep(3000);

  const seen = await G.evaluate(() => window.__goodbye);
  const after = seen.filter((s) => s.left);
  const says = after.map((s) => s.says + (s.asks ? ' [asks]' : ' [closes]'));
  const done = (s) => /reached the host|can close this page/.test(s.says);
  const first = after.findIndex(done);
  check(first > 0 && after.slice(first).every(done), 'once the page says it is done it stays done: ' + JSON.stringify(says));
  check(after.slice(0, first).every((s) => s.asks), 'from Leave until done, closing the page asks first');
  check(after.slice(0, first).every((s) => /^Please wait/.test(s.says)), 'until then its first words are "Please wait"');
  check(!after[after.length - 1].asks, 'done, it closes without asking');
  check(lockedWhileSending, 'the screen is kept awake while recordings are sent');
  await waitFor(async () => (await held()) === 0, 'the lock is let go', 5000).catch(() => {});
  check((await held()) === 0, 'and may sleep once they are');
  check((await G.title()) === 'Castcorder', 'the tab does not say REC after Leave: ' + await G.title());
}
