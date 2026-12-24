import { text, waitFor, check, sleep } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// Leaving and dropping out while a take records (walkthrough, 2026-12-23):
// the last producer left without a word and nobody in the call could stop
// the take; someone who dropped went unnoticed under "2 of 2 recording".
export async function leaveTakeChecks() {
  const { HTTP, link } = await ownHost('leavetake', { rendezvous: true, args: ['--open'] });
  // Not the loopback address: that counts as the host machine's own page.
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const status = async () => (await (await fetch(HTTP + '/status')).json()).take;
  const idle = async () => (await status()).startsWith('idle');
  const P = await openGuest('TP', [], HTTP, undefined, 'Pat', '&room=leavetake');
  const G = await openGuest('TG', [], base, undefined, 'Gus', '#' + frag);
  const R = await openGuest('TR', [], base, undefined, 'Ros', '#' + frag);
  for (const p of [P, G, R]) await p.click('#join');
  for (const p of [P, G, R]) await waitFor(async () => (await text(p, '#participant')).length > 0, 'leavetake: joined', 40000);
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#track-rollup').catch(() => '')) === '3 of 3 recording', 'all three record', 20000);

  // A guest sees that the others record too, not only the host (a tile with
  // no chip beside ones that say Recording looks left out of the take).
  const seen = await waitFor(async () => {
    const t = await G.locator('#remote .tile .tile-track:not([hidden])').allInnerTexts();
    return t.length === 2 && t.every((s) => s.trim() === 'Recording');
  }, 'the guest sees both others record', 8000).catch(() => false);
  check(seen, 'a guest sees "Recording" on the host\x27s and the other guest\x27s tile');

  // A guest's reload mid-take asks first (staying: the call goes on).
  let asked = false;
  G.once('dialog', async (d) => { asked = d.type() === 'beforeunload'; await d.dismiss(); });
  await G.evaluate(() => { location.reload(); });
  await waitFor(() => asked, 'the page asks', 5000).catch(() => {});
  check(asked, 'reloading a guest page during a take asks first');

  // Ros drops out: the producer is told, and the roll-up says so.
  await R.close();
  const told = await waitFor(async () => (await P.locator('#dropouts').count()) > 0, 'P is told', 40000).catch(() => false);
  check(told && (await text(P, '#dropouts')).includes('Ros is no longer in the call'), 'a producer is told who dropped out mid-take');
  const roll = await text(P, '#track-rollup');
  check(roll === '2 of 2 recording, 1 gone', 'the roll-up counts who dropped out: ' + roll);

  // Leave asks; leaving it recording leaves it to the rooms page.
  await P.click('#leave');
  const ask = await P.locator('#leave-ask').innerText({ timeout: 3000 }).catch(() => '');
  check(/nobody left in the call can stop it/.test(ask) && await P.isVisible('#leave'), 'Leave mid-take asks, and says nobody else can stop it');
  if (!ask) return;
  await P.keyboard.press('Escape');
  check((await P.locator('#leave-ask').count()) === 0, 'Escape closes the question and stays in the call');
  await P.click('#leave');
  await P.click('#leave-recording');
  await P.waitForSelector('#left-call', { state: 'visible', timeout: 10000 });
  check(!(await idle()), 'the take goes on: ' + await status());
  await waitFor(async () => (await text(P, '#sync-state')).includes('once it stops'), 'the wait is explained', 20000);
  check(true, 'You left says the files wait for the take to stop');
  await P.click('#left-home');
  const card = P.locator('.room-card[data-room="leavetake"]');
  await waitFor(async () => (await card.locator('.room-line').innerText()).startsWith('Recording take 1 since'), 'the home says a take records', 10000);
  await waitFor(async () => (await card.locator('.incoming-track[data-state="held"]').count()) > 0, 'held files say so', 15000);
  await card.locator('.home-stop-take').click();
  await waitFor(async () => await idle(), 'the home stopped it', 10000);
  check(true, 'the home shows the take and stops it');

  // Back in, a new take, "Stop and leave".
  await P.goto(HTTP + '/?room=leavetake');
  await P.click('#join');
  await waitFor(async () => P.isEnabled('#take-start'), 'P is back', 30000);
  await P.click('#take-start');
  await waitFor(async () => !(await idle()), 'take 2 records', 10000);
  await sleep(1000);
  await P.click('#leave');
  await P.click('#leave-stop');
  await P.waitForSelector('#left-call', { state: 'visible', timeout: 10000 });
  check(await idle(), 'Stop and leave stops the take, then leaves');

  // A first-time host: the files are one click away, and the name typed to
  // join is the name the home would otherwise still ask for.
  const opened = P.waitForRequest((r) => r.url().endsWith('/folder/open'), { timeout: 5000 }).catch(() => null);
  await P.click('#left-folder', { timeout: 3000 }).catch(() => {});
  const body = (await opened)?.postDataJSON();
  check(body?.room === 'leavetake' && !!body?.call, 'You left opens this call\x27s recordings folder: ' + JSON.stringify(body));
  check((await G.locator('#left-folder').count()) === 0, 'a guest is not offered the host\x27s folder');
  const person = await P.evaluate(() => fetch('/person', { headers: { 'X-Castcorder-Native': '1' } }).then((r) => r.json()));
  check(person.name === 'Pat', 'the name typed to join is this person\x27s name: ' + person.name);

  // The link opened twice in one browser: the second lobby says so before it
  // adds the person again, and stops once the first tab has left.
  const again = await G.context().newPage();
  await again.goto(G.url());
  const said = await waitFor(async () => again.isVisible('#lobby-other-tab'), 'the second tab says so', 10000).catch(() => false);
  check(said && await again.isEnabled('#join'), 'a second tab says this browser is in the call already, and can still join');
  check(!(await P.isVisible('#lobby-other-tab')), 'a browser that is not in the call is not told so');
  await G.click('#leave');
  const gone = await waitFor(async () => !(await again.isVisible('#lobby-other-tab')), 'the notice goes', 12000).catch(() => false);
  check(said && gone, 'the notice goes once the other tab left');
}
