import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { ctx } from './ctx.mjs';
import { check, sleep, text, waitFor } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// The home's "Rooms you joined" cards, Chromium, two installs on one
// rendezvous: Ann hosts the room, Pat's install joined it.
// - a guest of the room gets Join and Copy link, and no producer's menu;
// - trusted as a producer there, Pat's card is a card like one of her own
//   rooms: live with who is in it, Copy link, and a menu with Invite, plus
//   Start a fresh call and Continue this call while the room is not live;
// - an invite from it reaches Pat's contact with Ann's room's link, and does
//   not mark Pat's own room of the same name as invited to;
// - a page opened to start a fresh call says so and Join starts it; a guest
//   who opens one is refused in plain words and joins the current call next;
// - with Ann's host stopped, the card says so and keeps Join.
export async function joinedHomeChecks() {
  const native = { 'X-Castcorder-Native': '1', 'Content-Type': 'application/json' };
  const call = async (base, path, body) => {
    const r = await fetch(base + path, body === undefined
      ? { headers: native } : { method: 'POST', headers: native, body: JSON.stringify(body) });
    if (!r.ok) throw new Error(path + ' answered ' + r.status + ': ' + (await r.text()));
    return r.json();
  };
  const ann = await ownHost('joined-ann', { room: 'weekly', rendezvous: true });
  const rv = new URL(ann.link).origin;
  const pat = await ownHost('joined-pat', { room: 'weekly', args: ['--rendezvous', rv] });
  await waitFor(() => pat.log().includes('registered with the rendezvous'), 'joined home: Pat\x27s host registered', 30000);
  await call(ann.HTTP, '/person', { name: 'Ann' });
  await call(pat.HTTP, '/person', { name: 'Pat' });
  await call(ann.HTTP, '/rooms/rename', { room: 'weekly', title: 'Ann Weekly' });
  const patId = (await call(pat.HTTP, '/person')).id;
  const annId = (await call(ann.HTTP, '/person')).id;
  const [base, frag] = ann.link.split('/#');
  const hostId = (await call(ann.HTTP, '/settings')).host;
  const annRoom = async () => (await call(ann.HTTP, '/rooms')).rooms.find((r) => r.name === 'weekly');

  // Ann's room has a past call of two people, then a current one, live.
  const A = await openGuest('JA', [], ann.HTTP, undefined, 'Ann', '&room=weekly');
  await A.click('#join');
  const connected = (p, who) => waitFor(async () => (await text(p, '#state')) === 'connected', who + ' connected', 40000);
  await connected(A, 'Ann');
  const first = await waitFor(() => text(A, '#current-call'), 'Ann sees the call', 15000);
  const G = await openGuest('JG', [], base, undefined, 'Gus', '#' + frag);
  await G.click('#join');
  await connected(G, 'Gus');

  // Pat's home, before Ann made Pat a producer.
  writeFileSync(join(pat.LIB, 'joined-rooms.json'), JSON.stringify([
    { url: ann.link, host: hostId, room: 'weekly', title: 'Ann Weekly', last_ms: Date.now() - 7 * 86400000,
      calls: [{ id: '2026-01-02', started_ms: 1767340800000, takes: 3 }, { id: first, started_ms: Date.now(), takes: 0 }] },
  ]));
  const P = await openGuest('JP', [], pat.HTTP, undefined, 'Pat');
  await P.setViewportSize({ width: 1100, height: 760 });
  await P.goto(pat.HTTP + '/');
  const card = P.locator('#joined-cards li[data-joined-room="weekly"]');
  await card.waitFor({ timeout: 15000 });
  check((await card.locator('a.join-joined').innerText()).trim() === 'Join'
    && (await card.locator('a.join-joined').getAttribute('href')) === ann.link.replace(/^http:/, 'castcorder:'),
    'joined home: the room has a Join button that opens the call window');
  await card.locator('.copy-room-link').click();
  await waitFor(async () => (await card.locator('.copy-state').count()) === 1, 'joined home: Copy link says Copied', 5000);
  check((await P.evaluate(() => navigator.clipboard.readText())) === ann.link, 'joined home: Copy link copies the room\x27s call link');
  await waitFor(async () => (await card.getAttribute('data-state')) === 'online', 'joined home: the host answered', 20000);
  check((await card.locator('.room-menu').count()) === 0 && !(await card.innerText()).includes('call window'),
    'joined home: no producer, no menu');

  // Contacts, and a producer of Ann's room.
  const code = (await call(ann.HTTP, '/contacts/code', {})).links.find((l) => l.startsWith(rv));
  await call(pat.HTTP, '/contacts/add', { code });
  await waitFor(async () => (await call(pat.HTTP, '/contacts')).contacts.length === 1, 'joined home: Pat has a contact', 30000, 500);
  await call(ann.HTTP, '/rooms/trust', { room: 'weekly', person: patId, trust: true, producer: true });
  await P.reload();
  await waitFor(async () => (await card.locator('.chip.ok').count()) >= 1, 'joined home: the room is live', 30000);
  const live = await card.locator('.room-line').innerText();
  check(live.includes('Ann') && live.includes('Gus'), 'joined home: the card says who is in the call: ' + live);
  await waitFor(async () => (await call(pat.HTTP, '/contacts/rooms?person=' + annId)).installs[0]?.rooms.length === 1, 'joined home: Ann shares the room', 20000, 500);
  await sleep(3000);
  check(await P.locator('#shared-rooms').isHidden(), 'joined home: a joined room is not listed a second time as shared');
  await card.locator('.room-menu summary').click();
  check((await card.locator('.new-call').count()) === 0, 'joined home: a live room offers no fresh call from outside it');
  await card.locator('.invite-toggle').click();
  const row = card.locator('.invite-contact[data-person="' + annId + '"]');
  await row.locator('.send-invite').click();
  const got = await waitFor(async () => (await call(ann.HTTP, '/contacts')).invites[0], 'joined home: the invite arrives', 30000, 500);
  check(got.from === 'Pat' && got.link === ann.link && got.title === 'Ann Weekly', 'joined home: it carries the room\x27s own link: ' + JSON.stringify(got));
  await waitFor(async () => (await row.locator('.invite-state').innerText()) === 'Invited', 'joined home: the card says so', 15000);
  check((await P.locator('#rooms li[data-room="weekly"] .invite-state').first().textContent()) !== 'Invited',
    'joined home: Pat\x27s own room of the same name does not');

  // Everyone leaves: Pat can start a fresh call or continue a past one.
  for (const p of [G, A]) {
    await p.click('#leave');
    await waitFor(async () => (await text(p, '#state')) === 'left', 'left', 15000);
  }
  await waitFor(async () => !(await annRoom()).live, 'the room empties', 20000);
  await P.reload();
  await waitFor(async () => (await card.locator('.new-call').count()) === 1, 'joined home: Start a fresh call is offered', 30000);
  const to = (c) => ann.link.replace(/^http:/, 'castcorder:').replace('/#', '/?call=' + c + '#');
  check((await card.locator('.new-call').getAttribute('href')) === to('new'), 'joined home: it opens the room for a fresh call');
  await card.locator('.past-calls summary').click();
  check((await card.locator('.call-row[data-call="2026-01-02"] .continue-call').getAttribute('href')) === to('2026-01-02'),
    'joined home: a past call can be continued');
  check((await card.locator('.call-row[data-call="' + first + '"] .continue-call').count()) === 0
    && (await card.locator('.call-row[data-call="' + first + '"]').innerText()).includes('Next join'),
    'joined home: the current call is where Join lands');
  await card.locator('.room-menu summary').click();

  // A guest's page opened for a fresh call: refused, then the current one.
  await G.goto(base + '/?name=Gus&call=new#' + frag);
  await G.waitForSelector('#lobby-fresh');
  await A.goto(ann.HTTP + '/?room=weekly&call=new&name=Ann');
  check((await text(A, '#lobby-fresh')) === 'Joining starts a fresh call.', 'joined home: the lobby says a fresh call starts');
  await G.click('#join');
  // Nobody is in the producer-gated room yet, so Gus waits; Ann's fresh call lets him ask again.
  await A.click('#join');
  await connected(A, 'Ann (fresh call)');
  const second = await waitFor(() => text(A, '#current-call'), 'Ann sees the fresh call', 15000);
  check(second !== first, 'joined home: Join started a fresh call: ' + first + ' then ' + second);
  await waitFor(async () => (await text(G, '#join-note')).includes('Only a producer'), 'joined home: a guest cannot start one', 30000);
  check((await G.locator('#lobby-fresh').count()) === 0, 'joined home: and its page no longer says it would');
  await G.click('#join');
  await connected(G, 'Gus (current call)');
  check((await text(A, '#current-call')) === second, 'joined home: the guest\x27s next Join takes the current call');
  await sleep(200);

  // Ann's host stops.
  ann.host.kill();
  await P.reload();
  await waitFor(async () => (await card.innerText()).includes('Host offline'), 'joined home: the card says the host is offline', 40000);
  check((await card.locator('a.join-joined').count()) === 1, 'joined home: and keeps Join');
}
