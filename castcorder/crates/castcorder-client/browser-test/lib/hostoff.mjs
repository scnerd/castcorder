import { text, waitFor, check } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// The host is not there yet, or cannot be reached (walkthrough, 2026-12-23):
// a guest who came early read "reconnecting... (attempt 7 in 10 s)", and the
// host's own page said "Reachable from anywhere" without its rendezvous.
export async function hostOffChecks() {
  const { HTTP, link, host, rendezvous } = await ownHost('hostoff', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const G = await openGuest('OG', [], base, undefined, 'Gus', '#' + frag);
  // Someone new reads which show the link opens before joining.
  await fetch(HTTP + '/rooms/rename', {
    method: 'POST', headers: { 'X-Castcorder-Native': '1' }, body: JSON.stringify({ room: 'hostoff', title: 'The Late Show' }),
  });
  await G.reload();
  const named = await waitFor(async () => (await text(G, '.lobby-head h1')) === 'The Late Show', 'the lobby names the room', 15000).catch(() => false);
  check(named, 'the lobby of someone new names the room its link opens: ' + await text(G, '.lobby-head h1'));
  const H = await openGuest('OH', [], HTTP, undefined, 'Hal', '&room=hostoff');
  await H.goto(HTTP + '/');
  // Someone late, or back after a reload, reads that a take runs without them.
  const S = await openGuest('OS', [], HTTP, undefined, 'Sam', '&room=hostoff');
  await S.click('#join');
  check(!(await G.isVisible('#lobby-recording')), 'nothing records yet, and the lobby does not say so');
  await S.click('#take-start');
  await waitFor(async () => S.isVisible('#take-stop'), 'a take records', 20000);
  await G.reload();
  const live = await waitFor(async () => G.isVisible('#lobby-recording'), 'the lobby says a take records', 20000).catch(() => false);
  check(live && /^Take 1 is being recorded now/.test(await text(G, '#lobby-recording')), 'the lobby says that a take is being recorded without them');
  await S.click('#take-stop');
  await S.click('#leave');
  const foot = () => text(H, '#reachability');
  await waitFor(async () => (await foot()) === 'Reachable from anywhere', 'the host is online', 20000);

  // The rendezvous goes away: the host's page stops promising.
  rendezvous.kill('SIGSTOP');
  const off = await waitFor(async () => /^Not online/.test(await foot()), 'the home says it is not online', 90000).catch(() => false);
  rendezvous.kill('SIGCONT');
  check(off, 'the home says guests cannot join by link while it is not online: ' + await foot());
  await waitFor(async () => (await foot()) === 'Reachable from anywhere', 'back online', 60000);

  // The host goes away before the guest joins.
  await new Promise((resolve) => { host.once('exit', resolve); host.kill(); });
  // A page opened now says so before Join, too.
  await G.reload();
  const early = await waitFor(async () => G.isVisible('#lobby-offline'), 'the lobby says the host is not online', 20000).catch(() => false);
  check(early, 'the lobby says the host is not online yet, before Join');
  await G.fill('#name', 'Gus');
  await G.click('#join');
  const said = async () => (await G.locator('body').innerText()).split('\n').filter((l) => /host/i.test(l)).join(' | ');
  const told = await waitFor(async () => /The host isn't online/.test(await said()), 'the guest is told', 30000).catch(() => false);
  check(told, 'a guest who comes before the host is told the host is not online: ' + await said());
}
