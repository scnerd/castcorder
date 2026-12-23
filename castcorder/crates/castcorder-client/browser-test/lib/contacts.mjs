import { spawn } from 'node:child_process';
import { rmSync } from 'node:fs';
import { join } from 'node:path';
import { ctx } from './ctx.mjs';
import { check, text, waitFor } from './helpers.mjs';

// Contacts (docs/design.md "Contacts", cast-40e.2) through a rendezvous's
// mailbox, on the host machine's home in a real browser:
// - "Add a contact" on the first host's home makes a one-time contact code
//   naming the rendezvous; a second host install (another person) asks with
//   it through the mailbox and is added at once, with nothing to accept
//   (David, 2026-11-27): the home lists Bob and closes Add contact, and each
//   install lists the other;
// - presence: each install sees the other online through the mailbox, and
//   the home shows Bob online by device name; appear offline toggles there;
// - a nickname given on the home shows in the list;
// - the home trusts the contact in a room with the room card's picker, and
//   stops trusting them;
// - one-sided: the second install removes the first; the first still lists
//   it. Using a new code, the second install is added again.
// `HTTP`: the first host's localhost listener (http://...); `rendezvous`: host:port.
export async function contactsChecks({ HTTP, rendezvous }) {
  const { exe, dist, RESULTS, chromium, browsers, logs } = ctx;
  const native = { 'X-Castcorder-Native': '1', 'Content-Type': 'application/json' };
  const call = async (base, path, body) => {
    const r = await fetch(base + path, body === undefined
      ? { headers: native } : { method: 'POST', headers: native, body: JSON.stringify(body) });
    if (!r.ok) throw new Error(path + ' answered ' + r.status + ': ' + (await r.text()));
    return r.json();
  };

  // A second install, of its own person.
  const LIB = join(RESULTS, 'library-contacts-2');
  rmSync(LIB, { recursive: true, force: true });
  ctx.host10 = spawn(exe, ['--dist', dist, '--library', LIB, '--room', 'contacts-2', '--bind', '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0', '--rendezvous', 'http://' + rendezvous], { stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '';
  ctx.host10Log = '';
  ctx.host10.stdout.on('data', (d) => { out += d.toString(); });
  ctx.host10.stderr.on('data', (d) => { ctx.host10Log += d.toString(); });
  const HTTP2 = (await waitFor(() => out.match(/HOST_READY http=(\S+)/), 'contacts: second host ready', 20000))[1];
  await waitFor(() => ctx.host10Log.includes('registered with the rendezvous'), 'contacts: second host registered', 30000);
  await call(HTTP, '/person', { name: 'Ann Host' });
  await call(HTTP2, '/person', { name: 'Bob Guest' });
  const [ann, bob] = [await call(HTTP, '/person'), await call(HTTP2, '/person')];
  check(ann.id !== bob.id, 'contacts: the two installs are two persons');

  // The first host's home, in a browser.
  const browser = await chromium.launch({ headless: true });
  browsers.push(browser);
  const page = await (await browser.newContext()).newPage();
  logs.K = [];
  page.on('console', (m) => logs.K.push(m.text()));
  page.on('pageerror', (e) => logs.K.push('[pageerror] ' + e.message));
  await page.goto(HTTP + '/');
  // Contacts is a place of the home's left nav (cast-n56.1).
  await page.click('#nav-contacts');
  await page.waitForSelector('#add-contact');
  // Add contact opens a panel: copy my contact link (cast-40e.13), for
  // how long the maker picks and for one person or anyone (cast-ek4).
  await page.click('#add-contact');
  check(await page.locator('#contact-link-life').inputValue() === '1440' && await page.locator('#contact-link-once').isChecked(),
    'contacts: a new contact link lasts a day, for one person, unless picked');
  await page.selectOption('#contact-link-life', '4320');
  await page.click('#copy-contact-link');
  const link = await waitFor(async () => {
    const all = await page.locator('#contact-codes code').allTextContents();
    return all.find((l) => l.startsWith('http://' + rendezvous + '/'));
  }, 'contacts: the home shows a contact code naming the rendezvous', 15000, 250);
  check(link.includes('#contact.'), 'contacts: the home made a contact code: ' + link);
  const mine = (await call(HTTP, '/contacts')).links;
  check(mine.length === 1 && mine[0].once && mine[0].expires_ms - mine[0].made_ms === 3 * 86400000,
    'contacts: the link lasts the 3 days picked, for one person: ' + JSON.stringify(mine));

  // Bob's install asks with it, through the mailbox.
  await call(HTTP2, '/contacts/add', { code: link });
  const added = await waitFor(async () => {
    const a = (await call(HTTP2, '/contacts')).adding;
    return a && a.state !== 'waiting' ? a : null;
  }, 'contacts: Bob hears the answer', 30000, 500);
  check(added.state === 'added' && added.detail === 'Ann Host', 'contacts: Bob was added: ' + JSON.stringify(added));
  check((await call(HTTP2, '/contacts')).contacts.some((c) => c.id === ann.id && c.name === 'Ann Host'),
    'contacts: Bob lists Ann');
  await waitFor(async () => (await text(page, '#contact-list')).includes('Bob Guest'), 'contacts: the home lists Bob', 10000);
  check(await page.locator('#add-contact-panel').isHidden(), 'contacts: the new contact closed Add contact, so it shows');
  check(await page.getByRole('button', { name: 'Accept' }).count() === 0, 'contacts: nobody at Ann was asked to accept');
  check((await call(HTTP, '/contacts')).contacts.some((c) => c.id === bob.id), 'contacts: Ann lists Bob');
  // Her links that still work, with Cancel: the used one says so.
  await page.click('#add-contact');
  const row = await waitFor(async () => (await text(page, '#contact-links li')) || null, 'contacts: the home lists its links', 10000);
  check(row.includes('Link ') && row.includes(' until ') && row.includes('for one person, used') && row.includes('Copy'), 'contacts: the home lists the used link: ' + row);
  // A wrong link, sent with Enter: said in the panel, beside what was pasted.
  await page.fill('#contact-code-input', 'https://example.com/');
  await page.press('#contact-code-input', 'Enter');
  const wrong = await waitFor(async () => /not a contact link/.test(await page.locator('.add-contact-said:visible').innerText({ timeout: 500 }).catch(() => '')), 'contacts: a wrong link is said', 8000).catch(() => false);
  check(wrong && (await page.inputValue('#contact-code-input')) === 'https://example.com/', 'contacts: a wrong link is refused in the panel, and stays to be corrected');
  await page.fill('#contact-code-input', '');
  await page.click('#contact-links li .cancel-contact-link');
  await waitFor(async () => (await call(HTTP, '/contacts')).links.length === 0
    && await page.locator('#contact-links li').count() === 0, 'contacts: the cancelled link is gone', 10000);
  check(true, 'contacts: Cancel stops a link');
  await page.click('#add-contact');

  // Presence (cast-40e.3): sealed pings through the mailbox, sent once they
  // pair, show each online to the other; the home says so on Bob's row.
  const seen = await waitFor(async () => {
    const t = await text(page, '#contacts-online li .contact-presence');
    return t.startsWith('Online on ') ? t : null;
  }, 'contacts: the home shows Bob online', 30000, 250);
  check(seen === 'Online on ' + bob.device_name, 'contacts: Bob online by his device name: ' + seen);
  await waitFor(async () => {
    const c = (await call(HTTP2, '/contacts')).contacts.find((x) => x.id === ann.id);
    return c && c.online.length === 1;
  }, 'contacts: Bob sees Ann online', 30000, 250);
  check(true, 'contacts: Bob sees Ann online through the mailbox');
  // Appear offline, on the home, is kept (and taken back).
  await page.click('#appear-offline');
  await waitFor(async () => (await call(HTTP, '/contacts')).appear_offline, 'contacts: Ann appears offline', 10000);
  await page.click('#appear-offline');
  await waitFor(async () => !(await call(HTTP, '/contacts')).appear_offline, 'contacts: Ann appears online again', 10000);
  check(true, 'contacts: appear offline toggles on the home');

  // A nickname, given on the home.
  // Picking Bob opens his detail pane, which asks for the rooms you share.
  await page.click('#contact-list li .contact-pick');
  await page.waitForSelector('#contact-detail .contact-shared');
  await page.fill('#contact-detail .contact-nickname', 'Bobby');
  await page.click('#contact-detail .save-nickname');
  await waitFor(async () => (await text(page, '#contact-list li .contact-name')) === 'Bobby (Bob Guest)',
    'contacts: the home shows the nickname', 10000);
  check(true, 'contacts: the nickname shows beside the name');

  // Room trust for Bob, picked on a room's card: Rooms, then the room's
  // ... menu, People and settings.
  await page.click('#nav-rooms');
  // Pinned by name: a room made below may sort before it.
  const firstRoom = await page.locator('#rooms li.room-card').first().getAttribute('data-room');
  const card = page.locator('#rooms li.room-card[data-room="' + firstRoom + '"]');
  await card.locator('.room-menu summary').click();
  await card.locator('.room-people-toggle').click();
  await card.locator('.trust-pick').selectOption(bob.id);
  await card.locator('.trust-person').click();
  await waitFor(async () => (await card.locator('.trusted-person').count()) === 1, 'contacts: the room lists Bob as trusted', 15000);
  const room = await card.getAttribute('data-room');
  const trusted = (await call(HTTP, '/rooms')).rooms.find((r) => r.name === room).persons;
  check(trusted.length === 1 && trusted[0] === bob.id, 'contacts: the room trusts Bob\x27s person: ' + JSON.stringify(trusted));
  // His role there (cast-40e.14): Producer, then Guest again.
  await card.locator('.trusted-person .person-role').selectOption('producer');
  await waitFor(async () => (await call(HTTP, '/rooms')).rooms.find((r) => r.name === room).producers.includes(bob.id),
    'contacts: Bob is a producer in the room', 10000);
  await card.locator('.trusted-person .person-role').selectOption('guest');
  await waitFor(async () => (await call(HTTP, '/rooms')).rooms.find((r) => r.name === room).producers.length === 0,
    'contacts: Bob is a guest in the room again', 10000);
  check(true, 'contacts: Room settings > People sets a trusted person\x27s role');
  // A new room trusts the people picked for it.
  await page.fill('#new-room-name', 'With Bob');
  await page.selectOption('#new-room-pick', bob.id);
  await page.waitForSelector('#new-room-people .new-room-person[data-person="' + bob.id + '"]');
  await page.click('#create-room');
  const made = await waitFor(async () => (await call(HTTP, '/rooms')).rooms.find((r) => r.persons.includes(bob.id) && r.name !== room),
    'contacts: the new room trusts Bob', 10000, 250);
  check(true, 'contacts: a new room trusts the contacts picked for it: ' + made.name);
  // Contact links (cast-40e.4): Bob's install opens one to Ann's through
  // the mailbox and learns the room she trusts him in, with its call link.
  const shared = await call(HTTP2, '/contacts/rooms?person=' + encodeURIComponent(ann.id));
  const rooms = shared.installs.flatMap((i) => i.rooms);
  check(shared.installs.length === 1 && rooms.some((r) => r.room === room && r.link),
    'contacts: over a contact link Bob learns Ann shares ' + room + ' with its call link: ' + JSON.stringify(shared));
  // And the home asks Bob's install the same way, from his row.
  await page.click('#nav-contacts');
  await page.click('#contact-detail .shared-rooms');
  const line = await waitFor(async () => {
    const t = await text(page, '#contact-detail .contact-shared');
    return t && t !== 'Asking...' ? t : null;
  }, 'contacts: the home shows the rooms Bob shares', 30000, 250);
  check(line.startsWith('No rooms you share') || line.startsWith('Rooms you share'),
    'contacts: the home asked Bob over a contact link: ' + line);
  // Back to Rooms: the room's card (and its open People panel) is there.
  await page.click('#nav-rooms');
  // Invites (cast-40e.5): from the room's ... menu, Ann invites Bob to the
  // room's call; it reaches his install over a contact link.
  await card.locator('.room-menu summary').click();
  await card.locator('.invite-toggle').click();
  await card.locator('.invite-contact[data-person="' + bob.id + '"] .send-invite').click();
  const invited = await waitFor(async () => {
    const v = await call(HTTP2, '/contacts');
    return v.invites.length === 1 ? v.invites[0] : null;
  }, 'contacts: the invite reaches Bob', 30000, 500);
  check(invited.from === 'Ann Host' && invited.room === room && invited.link.includes('#'),
    'contacts: Bob is invited to ' + room + ' by Ann with the call link: ' + JSON.stringify(invited));
  await waitFor(async () => (await card.locator('.invite-contact[data-person="' + bob.id + '"] .invite-state').textContent()) === 'Invited',
    'contacts: the room card says Bob is invited', 15000);
  await call(HTTP2, '/contacts/invite/dismiss', { id: invited.id });
  // By id: the room trusts Bob, so its call starting can also invite him
  // on its own (cast-ogcq) and that invite may land just after this one.
  check(!(await call(HTTP2, '/contacts')).invites.some(i => i.id === invited.id), 'contacts: Bob dismissed the invite');
  // And from Contacts: Bob's row's Invite, then the room in his pane.
  await page.click('#nav-contacts');
  await page.click('#contact-list li .invite-contact');
  await page.click('#contact-detail .invite-room[data-room="' + room + '"] .send-invite-room');
  const invitedAgain = await waitFor(async () => {
    const v = await call(HTTP2, '/contacts');
    return v.invites.length === 1 ? v.invites[0] : null;
  }, 'contacts: the invite from Contacts reaches Bob', 30000, 500);
  await waitFor(async () => (await text(page, '#contact-detail .invite-room[data-room="' + room + '"] .invite-room-state')) === 'Invited',
    'contacts: Bob\x27s pane says he is invited', 15000);
  check(invitedAgain.room === room, 'contacts: invited from the Contacts page too');
  check((await page.getAttribute('#contact-detail .invite-room[data-room="' + room + '"] .join-invited', 'href')) === '/?room=' + room, 'contacts: and Ann can go there from beside it');
  await call(HTTP2, '/contacts/invite/dismiss', { id: invitedAgain.id });
  await page.click('#nav-rooms');
  await card.locator('.untrust-person').click();
  await waitFor(async () => (await card.locator('.trusted-person').count()) === 0, 'contacts: the room no longer trusts Bob', 15000);
  check(true, 'contacts: trust taken back on the room card');
  await page.click('#nav-contacts');

  // One-sided: Bob removes Ann; Ann still lists Bob.
  await call(HTTP2, '/contacts/remove', { person: ann.id });
  check((await call(HTTP2, '/contacts')).contacts.length === 0, 'contacts: Bob removed Ann');
  check((await call(HTTP, '/contacts')).contacts.some((c) => c.id === bob.id), 'contacts: removing is one-sided: Ann still lists Bob');
  // Bob uses a new code of Ann's: added again, Ann still one contact.
  const again = (await call(HTTP, '/contacts/code', {})).links.find((l) => l.startsWith('http://' + rendezvous + '/'));
  await call(HTTP2, '/contacts/add', { code: again });
  const readded = await waitFor(async () => {
    const a = (await call(HTTP2, '/contacts')).adding;
    return a && a.state !== 'waiting' ? a : null;
  }, 'contacts: Bob added again', 30000, 500);
  check(readded.state === 'added' && (await call(HTTP2, '/contacts')).contacts.some((c) => c.id === ann.id)
    && (await call(HTTP, '/contacts')).contacts.filter((c) => c.id === bob.id).length === 1,
  'contacts: a new code pairs them again: ' + JSON.stringify(readded));
  // Settings > Connection and Recordings folder (cast-n56.2), on Ann's
  // home: registered with the rendezvous, presence on, the folder and its
  // free space.
  await page.click('#nav-settings');
  const reach = await waitFor(async () => {
    const t = await text(page, '#status-reach');
    return t && t.includes('Guests can reach you from anywhere') ? t : null;
  }, 'settings: Ann reachable from anywhere', 15000, 250);
  check(true, 'settings: ' + reach);
  const settings = await call(HTTP, '/settings');
  check(settings.health.connected === true && ['ready', 'none'].includes(settings.health.relay),
    'settings: the rendezvous connection and relay: ' + JSON.stringify(settings.health));
  check((await text(page, '#status-presence')).includes('Contacts see you as online'), 'settings: presence on');
  check((await text(page, '#library-path')).length > 0 && (await text(page, '#disk-free')).includes(' free'),
    'settings: the folder and its free space: ' + (await text(page, '#disk-free')));
  check(!logs.K.some((l) => l.startsWith('[pageerror]')), 'contacts: the home raised no page errors');
  ctx.host10.kill();
}
