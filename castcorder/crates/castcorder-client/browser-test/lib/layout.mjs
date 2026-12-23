import { spawn } from 'node:child_process';
import { join } from 'node:path';
import { rmSync, mkdirSync } from 'node:fs';
import { ctx } from './ctx.mjs';
import { waitFor, text, check, withLan } from './helpers.mjs';
import { openGuest } from './guest.mjs';

// The call stage's layout (cast-m429) in Chromium, three people on a host of
// its own: the producer P (host machine's page, People and Transcript open
// beside the stage, as by default) and LAN guests L1 and L2. The tiles fit
// the stage at 16:9, all one size and none overlapping; pinning L1 shows it
// large with the others in a strip, Unpin goes back, a pinned participant
// who leaves takes the pin with them, and a phone keeps its own layout.

async function boxes(page) {
  return page.evaluate(() => {
    const stage = document.querySelector('.stage').getBoundingClientRect();
    const tiles = [...document.querySelectorAll('.stage > .tile, #remote > .tile')].map((t) => {
      const r = t.getBoundingClientRect();
      return { key: t.getAttribute('data-origin') || 'self', x: r.x, y: r.y, w: r.width, h: r.height, pinned: t.classList.contains('pinned') };
    });
    return { stage: { x: stage.x, y: stage.y, w: stage.width, h: stage.height }, tiles };
  });
}

const overlap = (a, b) => a.x < b.x + b.w - 1 && b.x < a.x + a.w - 1 && a.y < b.y + b.h - 1 && b.y < a.y + a.h - 1;

export async function layoutChecks() {
  const { MODE, exe, dist, RESULTS } = ctx;
  const LIB = join(RESULTS, 'library-layout-' + MODE);
  rmSync(LIB, { recursive: true, force: true });
  mkdirSync(RESULTS, { recursive: true });
  ctx.host16 = spawn(exe, ['--dist', dist, '--library', LIB, '--room', 'layout-test', '--bind', '127.0.0.1',
    '--port', '0', '--http-port', '0', '--udp-port', '0', '--open'], { stdio: ['ignore', 'pipe', 'pipe'] });
  ctx.host16Log = '';
  ctx.host16.stderr.on('data', (d) => { ctx.host16Log += d.toString(); });
  const [HTTP, HTTPS] = await new Promise((resolve, reject) => {
    let buf = '';
    const t = setTimeout(() => reject(new Error('layout host did not print HOST_READY')), 20000);
    ctx.host16.stdout.on('data', (d) => {
      buf += d.toString();
      const m = buf.match(/HOST_READY http=(\S+) https=(\S+)/);
      if (m) { clearTimeout(t); resolve([m[1], m[2]]); }
    });
  });
  const P = await openGuest('P', [], HTTP);
  await P.setViewportSize({ width: 1280, height: 800 });
  const L1 = await openGuest('L1', [], withLan(HTTPS, LIB, 'layout-test'));
  const L2 = await openGuest('L2', [], withLan(HTTPS, LIB, 'layout-test'));
  for (const p of [P, L1, L2]) await p.click('#join');
  await waitFor(async () => (await P.locator('#remote > .tile').count()) === 2, 'P sees both guests\' tiles', 30000);

  // Grid: one size, 16:9, inside the stage, no overlaps, larger than the
  // old single column's 180 px tall strips.
  // Settled: the same two samples apart (the layout is checked 4 times a second).
  let prev = '';
  const grid = await waitFor(async () => {
    const b = await boxes(P);
    const same = JSON.stringify(b) === prev;
    prev = JSON.stringify(b);
    return same && b.tiles.length === 3 && b.tiles.every((t) => Math.abs(t.w / t.h - 16 / 9) < 0.03) ? b : null;
  }, 'P\'s three tiles settle at 16:9', 10000, 600);
  const [a] = grid.tiles;
  check(grid.tiles.every((t) => Math.abs(t.w - a.w) < 2 && Math.abs(t.h - a.h) < 2), 'every tile the same size: ' + JSON.stringify(grid.tiles));
  check(grid.tiles.every((t) => t.x >= grid.stage.x - 1 && t.x + t.w <= grid.stage.x + grid.stage.w + 1),
    'tiles stay inside the stage\'s width: ' + JSON.stringify(grid));
  check(grid.tiles.every((t) => t.y >= grid.stage.y - 1 && t.y + t.h <= grid.stage.y + grid.stage.h + 1),
    'and its height, with nothing to scroll: ' + JSON.stringify(grid));
  check(!grid.tiles.some((t, i) => grid.tiles.slice(i + 1).some((u) => overlap(t, u))), 'no tiles overlap');
  check(a.h > 180, 'beside two panels, three tiles are larger than the old 180 px strips: ' + JSON.stringify(a));

  // Two above one: the last row sits in the middle.
  await P.setViewportSize({ width: 1800, height: 800 });
  const two = await waitFor(async () => {
    const b = await boxes(P);
    return b.tiles.length === 3 && Math.abs(b.tiles[0].y - b.tiles[1].y) < 2 && b.tiles[2].y > b.tiles[0].y + 50 ? b : null;
  }, 'two tiles above one', 10000, 600);
  const last = two.tiles[2];
  check(Math.abs(last.x + last.w / 2 - (two.tiles[0].x + two.tiles[1].x + two.tiles[1].w) / 2) < 3,
    'a last row that is not full sits in the middle: ' + JSON.stringify(two.tiles));
  await P.setViewportSize({ width: 1280, height: 800 });

  // Pin L1: large, the others small in a strip.
  const l1 = grid.tiles.find((t) => t.key.startsWith('L1'));
  check(!!l1, 'L1 has a tile: ' + JSON.stringify(grid.tiles.map((t) => t.key)));
  const l1Tile = P.locator('#remote > .tile[data-origin="' + l1.key + '"]');
  await l1Tile.hover();
  await l1Tile.locator('.tile-pin').click();
  const spot = await waitFor(async () => {
    const b = await boxes(P);
    return b.tiles.find((t) => t.key === l1.key)?.pinned ? b : null;
  }, 'L1 is pinned', 5000);
  const big = spot.tiles.find((t) => t.key === l1.key);
  const small = spot.tiles.filter((t) => t.key !== l1.key);
  check(small.every((t) => big.w * big.h > 2.5 * t.w * t.h), 'the pinned tile is much larger than the strip: ' + JSON.stringify(spot.tiles));
  check(!spot.tiles.some((t, i) => spot.tiles.slice(i + 1).some((u) => overlap(t, u))), 'pinned layout: no tiles overlap');
  check((await l1Tile.locator('.tile-pin').textContent()) === 'Unpin', 'its button now says Unpin');
  await l1Tile.locator('.tile-pin').click();
  await waitFor(async () => {
    const b = await boxes(P);
    return b.tiles.every((t) => !t.pinned && Math.abs(t.w - b.tiles[0].w) < 2);
  }, 'Unpin goes back to the grid', 5000);
  check(true, 'Unpin goes back to an even grid');

  // Pinned, then they leave: the grid comes back with two tiles.
  await l1Tile.hover();
  await l1Tile.locator('.tile-pin').click();
  await waitFor(async () => (await boxes(P)).tiles.some((t) => t.pinned), 'L1 pinned again', 5000);
  await L1.click('#leave');
  const after = await waitFor(async () => {
    const b = await boxes(P);
    return b.tiles.length === 2 && b.tiles.every((t) => !t.pinned && Math.abs(t.w - b.tiles[0].w) < 2)
      && b.tiles[0].w > 300 ? b : null;
  }, 'L1 left and the pin went with them', 20000);
  check(Math.abs(after.tiles[0].w - after.tiles[1].w) < 2, 'two even tiles after a pinned participant left: ' + JSON.stringify(after.tiles));

  // A phone keeps its own layout: nothing set inline.
  await P.setViewportSize({ width: 390, height: 844 });
  await waitFor(async () => P.evaluate(() => !document.querySelector('.stage').getAttribute('style')
    && !document.querySelector('.stage').classList.contains('fitted')), 'a phone-width page drops the fitted layout', 5000);
  check(true, 'a phone-width page keeps the phone layout');
  const clear = await P.evaluate(() => {
    const own = document.querySelector('.stage > .tile').getBoundingClientRect();
    const level = document.querySelector('#remote .tile:last-child .tile-level').getBoundingClientRect();
    return level.width > 0 && level.right <= own.left;
  });
  check(clear, 'the own picture on a phone leaves the last person\x27s level in sight');
  console.log('layout: grid ' + Math.round(a.w) + 'x' + Math.round(a.h) + ', pinned ' + Math.round(big.w) + 'x' + Math.round(big.h));
}
