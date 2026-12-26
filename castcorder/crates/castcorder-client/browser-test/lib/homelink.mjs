import { spawn } from 'node:child_process';
import { rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { ctx } from './ctx.mjs';
import { waitFor, text, check } from './helpers.mjs';
import { openGuest } from './guest.mjs';

// The home's You card and linking a browser profile to a person (cast-40e.8,
// cast-x4j), chromium and firefox, on a host of its own:
// - a fresh install's Rooms page asks for a name until one is saved
//   (cast-evgr);
// - the host machine's home shows its person (name, this device's fingerprint);
// - "Rooms you joined" and "Link a device" each show a visible result: a
//   message inside the viewport, and for the link a code to open elsewhere;
// - a second browser profile opens that link over the LAN and asks to be
//   linked; the home lists the request with the fingerprint the browser shows,
//   approves it, and the browser says it is linked to the person; the You card
//   then lists the browser among the person's devices.
export async function homeLinkChecks() {
  const { MODE, exe, dist, RESULTS, chromium, firefox, browsers } = ctx;
  const LIB = join(RESULTS, 'library-homelink-' + MODE);
  rmSync(LIB, { recursive: true, force: true });
  ctx.host11 = spawn(exe, ['--dist', dist, '--library', LIB, '--room', 'main-show', '--bind', MODE === 'firefox' ? '0.0.0.0' : '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0'], { stdio: ['ignore', 'pipe', 'pipe'] });
  ctx.host11Log = '';
  ctx.host11.stderr.on('data', (d) => { ctx.host11Log += d.toString(); });
  const HTTP11 = await new Promise((resolve, reject) => {
    let buf = '';
    const t = setTimeout(() => reject(new Error('home-link host did not print HOST_READY')), 20000);
    ctx.host11.stdout.on('data', (d) => {
      buf += d.toString();
      const m = buf.match(/HOST_READY http=(\S+)/);
      if (m) { clearTimeout(t); resolve(m[1]); }
    });
  });
  const inView = (page, sel) => page.evaluate((s) => {
    const r = document.querySelector(s).getBoundingClientRect();
    return r.width > 0 && r.height > 0 && r.top >= 0 && r.bottom <= window.innerHeight;
  }, sel);

  const P = await openGuest('H', [], HTTP11, undefined, 'Pat');
  await P.setViewportSize({ width: 1000, height: 500 });
  // Nothing joined yet: no "Rooms you joined" heading, and no contacts means
  // an empty-state line, not "Online 0 / Offline 0" (cast-zf2a).
  await P.goto(HTTP11 + '/');
  await P.waitForSelector('#contact-list', { state: 'attached', timeout: 15000 });
  check(!(await text(P, '#home-main, .home-main')).includes('Rooms you joined'), 'home: no "Rooms you joined" while nothing is joined');
  check((await text(P, '#contact-list')).includes('No contacts yet') && !(await text(P, '#contact-list')).includes('Offline'),
    'contacts: an empty list says so instead of counting 0 and 0');
  // A fresh install has no name: the Rooms page asks for one until it is
  // saved (cast-evgr), and the nav then names the person.
  await waitFor(async () => await P.locator('#ask-name').isVisible(), 'a fresh install asks for a name on the Rooms page', 10000);
  check((await text(P, '#home-who')) === 'You', 'before a name is saved the nav says You');
  await P.fill('#first-name', 'Pat');
  await P.press('#first-name', 'Enter');
  await waitFor(async () => (await text(P, '#home-who')) === 'Pat', 'the saved name shows in the nav', 10000);
  await waitFor(async () => await P.locator('#ask-name').isHidden(), 'the name prompt goes once a name is saved', 10000);
  check(true, 'saving a name from the Rooms page names the person and the prompt goes');
  await P.goto(HTTP11 + '/');
  await P.waitForSelector('#contact-list', { state: 'attached', timeout: 15000 });
  await waitFor(async () => (await text(P, '#home-who')) === 'Pat', 'the home loaded the person', 10000);
  check(await P.locator('#ask-name').isHidden(), 'a named person is not asked again after a reload');
  // The rooms the app's call window joined elsewhere, as it hands them to the
  // app (cast-n56.9; the host keeps the list in its library): shown as cards.
  writeFileSync(join(LIB, 'joined-rooms.json'), JSON.stringify([
    { url: 'https://rv.example.org/v/1/#hostid.secret', host: 'hostid', room: 'Their-show', last_ms: 1700000000000,
      calls: [{ id: 'c1', started_ms: 1699990000000, takes: 1 }, { id: 'c2', started_ms: 1700000000000, takes: 2 }] },
    { url: 'https://rv.example.org/v/1/#gone.secret', host: 'gone', room: 'Old-show', removed: true, calls: [] },
  ]));
  await P.goto(HTTP11 + '/');
  await P.waitForSelector('#joined-cards li[data-joined-room="Their-show"]', { timeout: 15000 });
  const theirs = P.locator('#joined-cards li[data-joined-room="Their-show"]');
  check((await theirs.textContent()).includes('Calls you were in (2)'), 'the home lists a room the app joined elsewhere as a card with its calls');
  check((await theirs.locator('a.join-joined').getAttribute('href')) === 'castcorder://rv.example.org/v/1/#hostid.secret',
    'its card opens the room in the app\x27s call window');
  // "Report a bug" opens the bug-report issue form with this app's version and system
  // filled in (cast-0wr), in a new tab, not over the home.
  const bug = await waitFor(async () => {
    const h = await P.getAttribute('#report-bug', 'href');
    return h && h.includes('&version=') && h.includes('&system=') ? h : null;
  }, 'the home links to the bug report with version and system', 10000, 250).catch(() => null);
  check(bug !== null && bug.startsWith('https://github.com/scnerd/castcorder/issues/new?template=bug_report.yml&version=')
    && (await P.getAttribute('#report-bug', 'target')) === '_blank',
    'the home offers Report a bug: the issue form with version and system filled in, in a new tab' + (bug ? ' (' + bug + ')' : ''));
  const old = P.locator('#joined-cards li[data-joined-room="Old-show"]');
  check((await old.textContent()).includes('Removed') && (await old.locator('a').count()) === 0,
    'a room the device was removed from says so and offers no way in');
  check(await P.locator('#update-ready').isHidden(), 'a host whose app does not update itself offers no update on the home');
  // Replacing a room's link asks first (cast-7jv): it breaks every copy of the
  // old link, so one click on the menu item does nothing until confirmed.
  const mainCard = P.locator('#rooms li[data-room="main-show"]');
  await mainCard.locator('.room-menu summary').click();
  await mainCard.locator('.regen-room-link').click();
  await waitFor(async () => await mainCard.locator('.room-replace').isVisible(), 'the room asks before replacing its link', 5000);
  check((await mainCard.locator('.room-replace').textContent()).includes('old link stops working'),
    'the question says the old link stops working');
  check(!(await text(P, '#home-message')).includes('New call link made'), 'nothing was replaced by asking');
  await mainCard.locator('.cancel-replace').click();
  await waitFor(async () => !(await mainCard.locator('.room-replace').isVisible()), 'Cancel closes the question', 5000);
  check(true, 'Cancel leaves the link alone');
  // The You card is in Settings, a place of the home's left nav (cast-n56.1).
  await P.click('#nav-settings');
  // Settings, App: Report a bug as in the nav's foot, which narrow windows hide; Start at login
  // only where an app embeds the host, so not here.
  await waitFor(async () => (await P.getAttribute('#settings-report-bug', 'href')) === bug,
    'Settings has the same Report a bug link', 10000);
  check((await P.getAttribute('#settings-report-bug', 'target')) === '_blank', 'Settings opens it in a new tab');
  check((await P.locator('#start-at-login').count()) === 0, 'a host with no app offers no Start at login');
  await P.waitForSelector('#person #link-device', { timeout: 15000 });
  // The card fills its fields from the host once; type after that.
  await waitFor(async () => (await P.inputValue('#device-name')).length > 0, 'the You card loaded the person', 10000);
  await P.fill('#person-name', 'Pat Person');
  await P.click('#save-person');
  await waitFor(async () => (await text(P, '#person-message')) === 'Saved.', 'the You card says it saved the name', 10000);
  check((await text(P, '#linked-devices .this-device .small')).split('fingerprint ')[1]?.trim().length > 0,
    'the You card shows this device\x27s fingerprint');

  // "Link a device": a link to open on the other browser, shown in view.
  await P.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
  await P.locator('#link-device').scrollIntoViewIfNeeded();
  await P.click('#link-device');
  await waitFor(async () => (await P.locator('#link-codes li code').count()) > 0, '"Link a device" shows a link', 10000);
  await waitFor(() => inView(P, '#person-message'), 'the message beside "Link a device" is in view', 5000);
  check((await text(P, '#person-message')).includes('Open this link on the new device'), '"Link a device" says what to do with the link');
  const link = (await P.locator('#link-codes li code').first().textContent()).trim();
  check(link.includes('#link.'), 'the link carries a one-time code: ' + link.slice(0, 40));

  // A second browser profile asks to be linked over the LAN.
  const browser = await (MODE === 'firefox' ? firefox : chromium).launch({ headless: true });
  browsers.push(browser);
  const L = await (await browser.newContext({ ignoreHTTPSErrors: true })).newPage();
  const errors = [];
  L.on('pageerror', (e) => errors.push(e.message));
  await L.goto(link);
  await L.waitForSelector('#link-this:not([disabled])', { timeout: 15000 });
  await L.fill('#link-name', 'Lab browser');
  await L.click('#link-this');
  const row = P.locator('#link-requests li[data-device]');
  await waitFor(async () => (await row.count()) === 1, 'the home lists the link request', 30000, 500);
  const fp = (await text(P, '#link-requests li[data-device] .muted')).replace('Fingerprint', '').trim();
  check(fp.length > 0 && (await text(L, '#link-fingerprint')).includes(fp), 'the home and the browser show the same fingerprint (' + fp + ')');
  await P.click('#link-requests .approve-link');
  await waitFor(async () => { const t = await text(L, '#link-state'); return t.startsWith('Linked') || t.startsWith('Not linked') ? t : null; },
    'the browser hears the approval', 30000);
  check((await text(L, '#link-state')) === 'Linked to Pat Person.', 'the browser says it is linked to Pat Person: ' + (await text(L, '#link-state')));
  await waitFor(async () => (await P.locator('#linked-devices li[data-device]:has-text("Lab browser")').count()) === 1,
    'the You card lists the linked browser', 10000);
  check((await row.count()) === 0, 'the approved request leaves the list');
  // cast-40e.6: Remove asks once more, then revokes the device.
  const lab = P.locator('#linked-devices li[data-device]:has-text("Lab browser")');
  await lab.locator('.revoke-device').click();
  check((await lab.locator('.revoke-device').innerText()).trim() === 'Remove for good?', 'Remove asks once more before revoking');
  check((await lab.count()) === 1, 'the first press of Remove keeps the device');
  await lab.locator('.revoke-device').click();
  await waitFor(async () => (await lab.count()) === 0, 'the revoked browser leaves the You card', 10000);
  check((await text(P, '#person-message')) === 'Device removed.', 'the You card says the device was removed');
  // cast-cs9: a computer that changed hands can leave the person; it asks twice.
  await P.click('.leave-person summary');
  check((await P.locator('#leave-person').innerText()).trim() === 'Leave', 'the You card offers Leave for a computer that changed hands');
  await P.click('#leave-person');
  check((await P.locator('#leave-person').innerText()).trim() === 'Leave for good?', 'Leave asks once more before leaving');
  check(errors.length === 0, 'the link page raised no page errors: ' + errors.join('; '));

  // The Rooms explanation is a dismissible tip that stays gone (cast-cjs).
  await P.click('#nav-rooms');
  const tip = P.locator('[data-hint="rooms-link"]');
  check(await tip.isVisible(), 'the Rooms page shows its explanation as a tip');
  await tip.locator('.hint-dismiss').click();
  check(!(await tip.isVisible()), 'Got it hides the tip');
  await P.reload();
  await P.click('#nav-rooms');
  check(!(await P.locator('[data-hint="rooms-link"]').isVisible()), 'a dismissed tip stays gone after a reload');
  // The left nav is pinned: scrolling the page's content leaves it in place.
  const navTop = () => P.evaluate(() => Math.round(document.querySelector('.home-nav').getBoundingClientRect().top));
  await P.evaluate(() => { const m = document.querySelector('.home-main'); m.scrollTop = m.scrollHeight; window.scrollTo(0, document.body.scrollHeight); });
  check((await navTop()) === 0, 'the left nav stays pinned at the top while the page scrolls');
  // Only inner areas scroll: the window itself has nowhere to go (a second, outer
  // scrollbar ran past the nav into empty space), and the place's own scrollbar sits
  // at the window's right edge instead of floating inside a centred column.
  const outer = await P.evaluate(() => ({
    docH: document.documentElement.scrollHeight, winH: window.innerHeight, y: window.scrollY,
    mainRight: Math.round(document.querySelector('.home-main').getBoundingClientRect().right), winW: window.innerWidth,
  }));
  check(outer.docH <= outer.winH && outer.y === 0, 'the home window itself never scrolls: ' + JSON.stringify(outer));
  check(outer.mainRight === outer.winW, 'the place beside the nav scrolls at the window\x27s edge: ' + JSON.stringify(outer));

  // Last: in Firefox a custom-scheme link leaves the page deaf to later clicks.
  // "Rooms you joined": say what it does, where the click happened.
  await P.click('#nav-rooms');
  await P.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
  await P.locator('#joined-rooms').scrollIntoViewIfNeeded();
  await P.click('#joined-rooms');
  await waitFor(async () => (await text(P, '#home-message')).includes('Rooms you joined'),
    '"Rooms you joined" says what it opens', 5000);
  await waitFor(() => inView(P, '#home-message'), 'the message beside "Rooms you joined" is in view', 5000);
  check(P.url().startsWith(HTTP11), 'the home stays open after "Rooms you joined"');
  // cast-qhv: a click after that link still works (in Firefox the page went deaf).
  await P.fill('#new-room-name', 'after-the-link');
  await P.click('#create-room');
  await waitFor(async () => (await text(P, '#rooms')).includes('after-the-link'),
    'the home still takes clicks after "Rooms you joined"', 10000);
  // cast-4imd: a status message clears itself; it used to stay up for good.
  await waitFor(async () => (await text(P, '#home-message')) === '',
    'the home status message clears on its own', 25000);

  // cast-66n: rename a room, then archive it and bring it back.
  const junk = P.locator('#rooms li[data-room="after-the-link"]');
  const linkBefore = await junk.locator('.room-link').textContent();
  await junk.locator('.room-menu summary').click();
  await junk.locator('.rename-room').click();
  await junk.locator('.rename-input').fill('Old test room');
  await junk.locator('.save-rename').click();
  await waitFor(async () => (await junk.locator('h2').textContent()) === 'Old test room', 'Rename shows the new name', 10000);
  check((await junk.locator('.room-link').textContent()) === linkBefore, 'a renamed room keeps its call link');
  await junk.locator('.room-menu summary').click();
  await junk.locator('.archive-room').click();
  await waitFor(async () => !(await junk.isVisible()), 'an archived room leaves the Rooms list', 10000);
  check((await P.locator('#toggle-archived-rooms').textContent()).includes('Show archived rooms (1)'), 'the list offers its archived room');
  await P.click('#toggle-archived-rooms');
  await waitFor(async () => await junk.isVisible(), 'Show archived rooms lists it again', 5000);
  check((await junk.locator('.room-title').textContent()).includes('Archived'), 'an archived room says so');
  await junk.locator('.room-menu summary').click();
  await junk.locator('.archive-room').click();
  await waitFor(async () => (await P.locator('#toggle-archived-rooms').count()) === 0 && await junk.isVisible(),
    'Unarchive puts the room back', 10000);
}
