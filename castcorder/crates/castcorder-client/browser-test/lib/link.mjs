// Call link (cast-s5g): the host machine's page shows the call link in the
// lobby before anyone joins (no rendezvous in this run, so the host's LAN
// https link with the call secret as #lan.<secret>), copyable; once joined, the producer's top bar shows it too.
import { check, waitFor, withLan } from './helpers.mjs';
import { ctx } from './ctx.mjs';

// The host prints its https URL with or without the trailing slash.
const HTTPS_LINK_OF = () => withLan(ctx.HTTPS.replace(/\/?$/, '/'), ctx.LIBRARY, 'browser-test');

export async function lobbyLinkChecks(A) {
  const lobby = A.locator('#call-link-lobby');
  const shown = await waitFor(async () => (await lobby.textContent()) || '', 'the lobby shows a call link', 15000);
  check(shown === HTTPS_LINK_OF(), 'the host machine\'s lobby shows the host\'s https link (' + shown + ')');
  await A.locator('.lobby [data-copy-link]').click();
  // The label changes once the clipboard write is done, not on the click.
  await waitFor(async () => (await A.locator('.lobby [data-copy-link]').textContent()).includes('Copied') || null, 'Copy in the lobby answers Copied', 5000);
  check(true, 'Copy in the lobby answers Copied');
  if (ctx.MODE !== 'firefox') {
    const clip = await A.evaluate(() => navigator.clipboard.readText());
    check(clip === HTTPS_LINK_OF(), 'the lobby Copy puts the link on the clipboard');
  }
}

export async function topBarLinkChecks(A, B) {
  const top = A.locator('#call-link-top');
  // The link sits behind Invite (cast-n56.5).
  check(!(await top.isVisible()), 'the top bar keeps the call link behind Invite');
  await A.click('#invite');
  const shown = await waitFor(async () => ((await top.isVisible()) && (await top.textContent())) || '', 'the top bar shows a call link', 15000);
  check(shown === HTTPS_LINK_OF(), 'the producer\'s top bar shows the call link (' + shown + ')');
  check((await B.locator('#call-link-top').count()) === 0 && (await B.locator('#invite').count()) === 0,
    'a guest\'s top bar has no Invite and no link');
  await A.click('#invite');
}

// Popups close on an outside click and on Escape (cast-1ft): the Invite menu
// and the Devices dialog, on the producer's page.
export async function popupCloseChecks(A) {
  const outside = () => A.mouse.click(2, 2);
  for (const [name, button, pop] of [
    ['Invite', '#invite', '.invite-pop'],
  ]) {
    await A.click(button);
    check(await A.locator(pop).isVisible(), name + ' menu opens');
    await outside();
    check(!(await A.locator(pop).isVisible()), 'a click outside closes the ' + name + ' menu');
    await A.click(button);
    await A.keyboard.press('Escape');
    check(!(await A.locator(pop).isVisible()), 'Escape closes the ' + name + ' menu');
    await A.click(button);
    await A.click(button);
    check(!(await A.locator(pop).isVisible()), 'its own button still closes the ' + name + ' menu');
  }
  // Opening one popup while another is open closes the first.
  await A.click('#invite');
  await A.click('#devices');
  await A.waitForSelector('#devices-dialog');
  check(!(await A.locator('.invite-pop').isVisible()), 'opening Devices closes Invite');
  await A.keyboard.press('Escape');
  // The Devices dialog: a click inside keeps it, outside closes it.
  await A.click('#devices');
  await A.waitForSelector('#devices-dialog');
  await A.locator('#devices-dialog h2').click();
  check((await A.locator('#devices-dialog').count()) === 1, 'a click inside the Devices dialog keeps it open');
  await outside();
  check((await A.locator('#devices-dialog').count()) === 0, 'a click outside closes the Devices dialog');
}
