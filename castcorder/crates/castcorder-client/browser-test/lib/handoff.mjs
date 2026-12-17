// The app delivers what its call window hands it (cast-5udb.6): in the app's
// call window, once the app answers `outbox_ready`, each finished item is
// copied into the install's outbox and then dropped from the page's own
// store, and the page never opens a sync-only connection of its own: the
// install's delivery service sends it, with no page.
//
// G is an app guest's call window: a page on a name that is not the host
// machine (`app.test`, mapped to the host's LAN listener), with the app's
// bridge (here a stand-in that keeps what it is handed, as the app's
// outbox_* commands do). G leaves mid-take; P stops it. G's track must reach
// the bridge whole and leave G's store, and the host must not get it from
// the page.
import { spawn } from 'node:child_process';
import { join } from 'node:path';
import { existsSync, mkdirSync, readdirSync, rmSync } from 'node:fs';
import { ctx } from './ctx.mjs';
import { waitFor, check, callDir, sleep, text, opfsNames, withLan } from './helpers.mjs';
import { openGuest } from './guest.mjs';

// The app's bridge as the call window sees it: the outbox commands keep
// each item's bytes and finish it once they are all there.
function bridge(c) {
  return c.addInitScript(() => {
    const items = window.__handed = {};
    window.__invoked = [];
    window.__TAURI_INTERNALS__ = {
      invoke: (cmd, args, opts) => {
        window.__invoked.push(cmd);
        if (cmd === 'outbox_ready') return Promise.resolve(true);
        if (cmd === 'outbox_status') {
          const it = items[args.offer];
          return Promise.resolve([!!(it && it.held), it ? it.have : 0]);
        }
        if (cmd === 'outbox_write') {
          const h = opts.headers;
          const it = items[h['x-offer']] = items[h['x-offer']] || { have: 0, held: false };
          if (Number(h['x-offset']) !== it.have) return Promise.reject(new Error('out of order'));
          it.have += args.length;
          return Promise.resolve(null);
        }
        if (cmd === 'outbox_finish') {
          const it = items[args.offer];
          if (!it) return Promise.reject(new Error('nothing written'));
          it.held = true;
          it.room = args.room;
          return Promise.resolve(null);
        }
        return Promise.resolve(null);
      },
    };
  });
}

export async function handoffChecks() {
  const { MODE, exe, dist, RESULTS } = ctx;
  const ROOM = 'handoff';
  const LIB = join(RESULTS, 'library-handoff-' + MODE);
  rmSync(LIB, { recursive: true, force: true });
  mkdirSync(RESULTS, { recursive: true });
  ctx.host20 = spawn(exe, ['--dist', dist, '--library', LIB, '--room', ROOM, '--bind', '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0', '--open'], { stdio: ['ignore', 'pipe', 'pipe'] });
  ctx.host20Log = '';
  ctx.host20.stderr.on('data', (d) => { ctx.host20Log += d.toString(); });
  const [HTTP, HTTPS] = await new Promise((resolve, reject) => {
    let buf = '';
    const t = setTimeout(() => reject(new Error('handoff host did not print HOST_READY')), 20000);
    ctx.host20.stdout.on('data', (d) => {
      buf += d.toString();
      const m = buf.match(/HOST_READY http=(\S+) https=(\S+)/);
      if (m) { clearTimeout(t); resolve([m[1], m[2]]); }
    });
  });
  const P = await openGuest('P', [], HTTP);
  // Not the host machine: the call window's page comes from elsewhere.
  const lan = HTTPS.replace('127.0.0.1', 'app.test');
  const G = await openGuest('G', ['--host-resolver-rules=MAP app.test 127.0.0.1'],
    withLan(lan, LIB, ROOM), bridge, 'Gil');
  await P.click('#join');
  await waitFor(async () => (await text(P, '#participant')).length > 0, 'P joined', 30000);
  await G.click('#join');
  await waitFor(async () => (await text(G, '#participant')).length > 0, 'G joined', 30000);
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  await waitFor(async () => (await text(P, '#take-status')).startsWith('recording'), 'the take records', 15000);
  await sleep(4000);
  await G.click('#leave');
  await sleep(1000);
  await P.click('#take-stop');
  await waitFor(async () => (await text(P, '#take-status')).startsWith('idle'), 'the take stopped', 10000);

  const handed = async () => G.evaluate(() => Object.values(window.__handed).filter((i) => i.held).length);
  const left = await waitFor(async () => {
    const names = (await opfsNames(G)).filter((n) => n.startsWith('take'));
    return (await handed()) > 0 && names.length === 0 ? names : null;
  }, 'G hands its take to the app and its store empties', 60000).catch(async () => opfsNames(G));
  check(Array.isArray(left) && left.length === 0 && (await handed()) > 0,
    'G\x27s take went to the app and left G: ' + JSON.stringify(left) + ', ' + (await handed()) + ' handed, invoked '
    + JSON.stringify([...new Set(await G.evaluate(() => window.__invoked))]));
  // Give a page that would deliver itself time to do it.
  await sleep(8000);
  const take = join(callDir(LIB, ROOM), 'take01');
  const gil = (existsSync(take) ? readdirSync(take) : []).filter((f) => f.startsWith('take01_Gil_'));
  check(gil.length === 0, 'the page sent nothing to the host itself (the install does): ' + gil.join(' '));
  check(!/sync-only connection accepted/.test(ctx.host20Log), 'G opened no sync-only connection');
  await P.click('#leave');
}
