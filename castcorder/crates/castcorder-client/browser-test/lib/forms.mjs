import { text, waitFor, check, sleep } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// Small things people coming from other call apps tripped on (walkthrough,
// 2026-12-23): Enter did nothing in any field, a room card drawn again lost
// what was typed in it, the top bar wrapped on a laptop, and a guest's own
// list named a room by its folder.
export async function formsChecks() {
  const { HTTP, link } = await ownHost('forms', { rendezvous: true, args: ['--open'] });
  const guestLink = (l) => l.replace('127.0.0.1', 'guest.localhost').split('/#');
  const H = await openGuest('FH', [], HTTP, undefined, 'Pat');
  await H.goto(HTTP + '/');
  await H.fill('#new-room-name', 'The Late Show');
  await H.press('#new-room-name', 'Enter');
  const card = H.locator('.room-card', { hasText: 'The Late Show' });
  const made = await waitFor(async () => (await card.count()) === 1, 'the room is made', 8000).catch(() => false);
  check(made, 'Enter in "New room name" makes the room');

  // A guest starts waiting while the room is being renamed: the card changes
  // around the field, which keeps its text and its focus.
  const own = H.locator('.room-card[data-room="forms"]');
  await own.locator('.room-menu summary').click();
  await own.locator('.rename-room').click();
  await own.locator('.rename-input').click();
  await own.locator('.rename-input').fill('Forms and Fields');
  const [base, frag] = guestLink(link);
  const G = await openGuest('FG', [], base, undefined, 'Gus', '#' + frag);
  await G.press('#name', 'Enter');
  const joined = await waitFor(async () => (await text(G, '#participant')).length > 0, 'G joined', 30000).catch(() => false);
  check(joined, 'Enter in the name field joins');
  if (!joined) return;
  await waitFor(async () => (await own.locator('.chip.ok').count()) > 0, 'the card turned live', 10000);
  check((await own.locator('.rename-input').inputValue()) === 'Forms and Fields', 'a card drawn again keeps the name being typed');
  await own.locator('.rename-input').press('Enter');
  await waitFor(async () => (await own.locator('h2').innerText()) === 'Forms and Fields', 'renamed', 8000);

  // The producer sets a password with Enter; the next guest types it and
  // presses Enter, and no problem is left over from the first try.
  const P = await openGuest('FP', [], HTTP, undefined, 'Pat', '&room=forms');
  await P.setViewportSize({ width: 1280, height: 800 });
  await P.click('#join');
  await waitFor(async () => P.isEnabled('#take-start'), 'P joined', 30000);
  await sleep(500);
  const tops = await P.evaluate(() => [...document.querySelectorAll('.topbar .right > *')].filter((e) => e.offsetWidth).map((e) => Math.round(e.getBoundingClientRect().top)));
  check(tops.length >= 5 && new Set(tops).size === 1, 'the top bar is one row at 1280 px: ' + tops.join(' '));
  const stage = await P.evaluate(() => document.querySelector('.main').offsetWidth);
  check(stage > 640, 'side panels leave the call at least half of a 1280 px page: ' + stage);
  await P.click('#open-people');
  await P.locator('details:has(#new-password)').evaluateAll((l) => l.forEach((d) => { d.open = true; }));
  await P.fill('#new-password', 'swordfish');
  await P.press('#new-password', 'Enter');
  await waitFor(async () => (await text(P, '#room-summary')).includes('password'), 'the password is set', 8000);
  const K = await openGuest('FK', [], base, undefined, 'Kim', '#' + frag);
  await K.press('#name', 'Enter');
  await K.waitForSelector('#password', { state: 'visible', timeout: 30000 });
  await K.fill('#password', 'swordfish');
  await K.press('#password', 'Enter');
  await waitFor(async () => (await text(K, '#participant')).length > 0, 'K joined', 30000);
  check((await text(K, '#errors')) === '', 'a password typed on the second try leaves no "problem" behind: ' + await text(K, '#errors'));

  // The guest's own list, and the lobby after a reload, name the room.
  await waitFor(async () => (await text(K, '#call-room')) === 'Forms and Fields', 'K sees the name', 8000);
  await K.click('#leave');
  await K.reload();
  await K.waitForSelector('#my-rooms-list h2', { timeout: 20000 });
  check((await text(K, '#my-rooms-list h2')) === 'Forms and Fields' && (await text(K, '.lobby-head h1')) === 'Forms and Fields',
    'a guest\'s list and lobby name the room as its host does');
}
