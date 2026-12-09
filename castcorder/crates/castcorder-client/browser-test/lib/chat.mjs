import { spawn } from 'node:child_process';
import { join } from 'node:path';
import { rmSync, mkdirSync, readdirSync, readFileSync, existsSync } from 'node:fs';
import { ctx } from './ctx.mjs';
import { waitFor, text, check, withLan } from './helpers.mjs';
import { openGuest } from './guest.mjs';

// The call's text chat end to end in Chromium, on a host of its own: the
// producer P (the host machine's page) and a LAN guest G. G types something
// that looks like markup; P sees an unread badge and a banner, opens the
// panel, and the message shows as plain text (no element made, no script
// run). P answers and G sees it. The call's folder keeps the chat. The
// phone's More button carries the unread count, since the top bar's
// buttons are hidden there.

export async function chatChecks() {
  const { MODE, exe, dist, RESULTS } = ctx;
  const LIB = join(RESULTS, 'library-chat-' + MODE);
  rmSync(LIB, { recursive: true, force: true });
  mkdirSync(RESULTS, { recursive: true });
  ctx.host15 = spawn(exe, ['--dist', dist, '--library', LIB, '--room', 'chat-test', '--bind', '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0', '--open'], { stdio: ['ignore', 'pipe', 'pipe'] });
  ctx.host15Log = '';
  ctx.host15.stderr.on('data', (d) => { ctx.host15Log += d.toString(); });
  const [HTTP, HTTPS] = await new Promise((resolve, reject) => {
    let buf = '';
    const t = setTimeout(() => reject(new Error('chat host did not print HOST_READY')), 20000);
    ctx.host15.stdout.on('data', (d) => {
      buf += d.toString();
      const m = buf.match(/HOST_READY http=(\S+) https=(\S+)/);
      if (m) { clearTimeout(t); resolve([m[1], m[2]]); }
    });
  });
  const P = await openGuest('P', [], HTTP);
  const G = await openGuest('G', [], withLan(HTTPS, LIB, 'chat-test'));
  for (const p of [P, G]) await p.click('#join');
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await waitFor(async () => (await text(G, '#participant')).length > 0, 'G joined', 30000);

  // G opens Chat from the top bar and types.
  check(await G.locator('#chat-unread').isHidden(), 'no unread badge before anyone types');
  await G.click('#open-chat');
  check((await text(G, '#chat-empty')).startsWith('Messages go to everyone'), 'an empty chat says who it reaches');
  const TYPED = '<img src=x onerror="window.__xss=1">can you hear me?';
  await G.fill('#chat-input', TYPED);
  await G.press('#chat-input', 'Enter');
  await waitFor(async () => (await G.locator('#chat-lines .chat-line:not(.pending)').count()) === 1, 'G sees its message said', 15000);
  check(await G.inputValue('#chat-input') === '', 'the box empties once sent');
  check(await G.locator('#chat-lines .chat-line.mine').count() === 1, 'G\'s own message is marked as its own');

  // P: badge and banner, then the panel shows it as text.
  await waitFor(async () => (await text(P, '#chat-unread')) === '1', 'P sees 1 unread on the Chat button', 15000);
  check((await text(P, '#chat-toast')).includes('G says'), 'P sees who wrote in the banner: ' + await text(P, '#chat-toast'));
  await P.click('#chat-toast-open');
  await waitFor(async () => P.locator('#chat').isVisible(), 'Reply opens the Chat panel', 5000);
  await waitFor(async () => P.locator('#chat-unread').isHidden(), 'opening the panel clears the badge', 5000);
  check(await P.locator('#chat-toast').count() === 0, 'and the banner');
  const shown = await P.evaluate(() => {
    const l = document.querySelector('#chat-lines .chat-line');
    return { who: l?.querySelector('.who')?.textContent, said: l?.querySelector('.said')?.textContent,
      imgs: document.querySelectorAll('#chat-lines img').length, xss: window.__xss === 1 };
  });
  check(shown.who === 'G' && shown.said === TYPED && shown.imgs === 0 && !shown.xss,
    'markup in a message is shown as text, never made into elements or run: ' + JSON.stringify(shown));

  // P answers; G, its panel open, sees it with no badge.
  await P.fill('#chat-input', 'loud and clear');
  await P.click('#chat-send');
  await waitFor(async () => (await G.evaluate(() => [...document.querySelectorAll('#chat-lines .said')].map((s) => s.textContent)))
    .includes('loud and clear'), 'G sees P\'s answer', 15000);
  check(await G.locator('#chat-unread').isHidden(), 'a message read in the open panel is not unread');

  // Closed panel, phone width: the count rides the More button.
  await G.click('#open-chat');
  await P.fill('#chat-input', 'one more');
  await P.press('#chat-input', 'Enter');
  await waitFor(async () => (await text(G, '#chat-unread')) === '1', 'G, its panel closed, sees 1 unread', 15000);
  const wide = G.viewportSize();
  await G.setViewportSize({ width: 390, height: 844 });
  await waitFor(async () => (await G.locator('#more-unread').isVisible()) && (await text(G, '#more-unread')) === '1',
    'on a phone the More button shows the unread count', 5000);
  await G.click('#dock-more');
  await G.click('#more-chat');
  await waitFor(async () => G.locator('#chat').isVisible(), 'More > Chat opens the panel on a phone', 5000);
  check(await G.locator('#more-unread').isHidden(), 'and clears the count');
  await G.setViewportSize(wide);

  // The call's folder keeps it.
  const calls = readdirSync(join(LIB, 'chat-test'), { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => d.name);
  const file = calls.map((c) => join(LIB, 'chat-test', c, 'chat.jsonl')).find((f) => existsSync(f));
  const saved = file ? readFileSync(file, 'utf8').trim().split('\n').map((l) => JSON.parse(l).text) : [];
  check(JSON.stringify(saved) === JSON.stringify([TYPED, 'loud and clear', 'one more']),
    'the call\'s folder keeps the chat: ' + JSON.stringify(saved));
  console.log('chat: ' + saved.length + ' messages');
}
