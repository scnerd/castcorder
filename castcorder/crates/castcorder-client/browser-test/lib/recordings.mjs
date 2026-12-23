// Where tracks are saved and whether they reached the host (bead cast-dal),
// checked during and after take 2 of e2e.mjs (every mode):
// - the host machine's page (A) shows the call's folder (<library>/<call>)
//   and take 2's tracks: B "recording" while the take records, then every
//   track "verified" (or "aligned");
// - B's "Your recordings" shows the segment its lost microphone ended as
//   "waiting" while the take records (nothing syncs then), and "delivered"
//   once the host has it;
// - B made a producer sees the same takes and states but not the folder.
// The Recordings panel's words (cast-n56.8): A lists take 2 as "Take 2 -
// m:ss - saved" with a row per person, the files folded away, and no "Your
// recordings" (the host machine's page); A and B are told "Take 2 saved" once
// it is, and the note then goes.
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { ctx } from './ctx.mjs';
import { waitFor, check, sleep, callDir, personAction } from './helpers.mjs';

const rows = (p, take) => p.evaluate((take) => [...document.querySelectorAll('#recordings li.take[data-take="' + take + '"] li.track')]
  .map((li) => ({ who: li.dataset.participant, file: li.dataset.file, state: li.dataset.state, text: li.textContent })), take);

const mine = (p) => p.evaluate(() => [...document.querySelectorAll('#your-recordings li')]
  .map((li) => ({ name: li.dataset.name, state: li.dataset.state, text: li.textContent })));

const norm = (s) => s.replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();

// Before take 2 stops: note every state of the "Take N saved" note.
export async function watchToasts(...pages) {
  for (const p of pages) {
    await p.evaluate(() => {
      window.__toasts = [];
      let last = '';
      const note = () => {
        const t = document.getElementById('take-toast');
        const now = t ? t.dataset.take + '|' + t.dataset.state + '|' + t.textContent.trim() : 'gone';
        if (now !== last) { window.__toasts.push(now); last = now; }
      };
      new MutationObserver(note).observe(document.body, { subtree: true, childList: true, attributes: true, characterData: true });
    });
  }
}

const toasts = (p) => p.evaluate(() => window.__toasts || []);

// While take 2 records: B's finished first segment waits, and A sees B recording.
export async function recordingsWhileRecording(A, B, seg1) {
  const name = (seg1.match(/take[0-9]+-[0-9]+-[A-Za-z0-9-]+/) || [seg1])[0];
  const row = await waitFor(async () => (await mine(B)).find((r) => r.name === name && r.state === 'waiting'),
    'B lists its first take 2 segment as waiting to sync', 15000).catch(() => null);
  check(!!row, 'B: "Your recordings" shows ' + name + ' waiting to sync while the take records'
    + (row ? '' : ' (saw ' + JSON.stringify(await mine(B)) + ')'));
  const rec = await waitFor(async () => (await rows(A, 2)).find((r) => r.who === 'B' && r.state === 'recording'),
    'host page shows B recording take 2', 10000).catch(() => null);
  check(!!rec, 'host page: take 2 lists B as recording while the take records');
  return name;
}

// After take 2 synced.
export async function recordingsAfterSync(A, B, seg1Name) {
  const want = norm(resolve(callDir(ctx.LIBRARY, 'browser-test')));
  const folder = await waitFor(async () => {
    const t = await A.locator('#recordings-folder').textContent({ timeout: 1000 }).catch(() => '');
    return t && norm(t) === want ? t : null;
  }, 'host page shows the call folder', 10000).catch(() => null);
  check(!!folder, 'host page shows the call folder ' + (folder || '(missing; want ' + want + ')'));
  check((await A.locator('#open-folder').count()) === 1, 'host page offers "Open recordings folder"');
  const done = (rs) => rs.length >= 3 && rs.every((r) => r.state === 'verified' || r.state === 'aligned');
  const take2 = await waitFor(async () => { const r = await rows(A, 2); return done(r) ? r : null; },
    'host page: every take 2 track verified', 20000).catch(() => null);
  check(!!take2, 'host page: take 2 tracks all reach verified: '
    + JSON.stringify(take2 || await rows(A, 2)));
  check(!!take2 && ['A', 'B'].every((w) => take2.some((r) => r.who === w && r.file.startsWith('take02_'))),
    'host page: take 2 lists A\'s and B\'s track files');
  const panel = await A.evaluate(() => {
    const li = document.querySelector('#recordings li.take[data-take="2"]');
    return li && {
      line: li.querySelector('.take-line').textContent,
      length: li.dataset.length,
      state: li.dataset.state,
      people: [...li.querySelectorAll('li.take-person')].map((p) => p.dataset.participant + ':' + p.dataset.state),
      folded: !li.querySelector('details.take-files').open,
      first: document.querySelector('#recordings li.take').dataset.take,
    };
  });
  check(!!panel && /^Take 2 \u00b7 \d+:\d\d \u00b7 saved$/.test(panel.line) && Number(panel.length) > 0 && panel.state === 'saved'
    && panel.people.join(',') === 'A:saved,B:saved' && panel.folded && panel.first === '2',
    'host page: Recordings lists take 2 newest first as length and saved, a row per person, files folded: ' + JSON.stringify(panel));
  // Which files to edit (walkthrough, 2026-12-23): a button on the take, and a
  // note in the call's folder for who opens that.
  const edit = A.locator('#recordings li.take[data-take="2"] .open-take');
  await waitFor(async () => (await edit.count()) === 1, 'take 2 can be opened to edit', 60000).catch(() => null);
  // People is the panel open by default: open Recordings, and go back after.
  await A.click('#open-recordings');
  const asked = A.waitForRequest((r) => r.url().endsWith('/folder/open'), { timeout: 10000 }).catch(() => null);
  const missed = await edit.click({ timeout: 10000 }).then(() => '', (e) => String(e.message));
  check(JSON.parse((await asked)?.postData() || '{}').take === 2,
    'host page: "Open to edit" opens take 2\'s lined-up tracks' + (missed && ': ' + missed));
  await A.click('#open-people');
  check(existsSync(join(resolve(callDir(ctx.LIBRARY, 'browser-test')), 'WHICH FILES TO EDIT.txt')), 'the call folder says which files to edit');
  // B dropped out mid-take and came back: two raw tracks, one file to edit.
  const flacs = () => readdirSync(join(callDir(ctx.LIBRARY, 'browser-test'), 'take02', 'aligned')).filter((f) => f.endsWith('.flac')).sort().join(' ');
  const joined = JSON.stringify(['take02_A_mic.aligned.flac take02_B_mic.aligned.flac', 2]);
  const files = async () => {
    const s = JSON.parse(readFileSync(join(callDir(ctx.LIBRARY, 'browser-test'), 'take02', 'aligned', 'take02_alignment.json'), 'utf8'));
    return JSON.stringify([flacs(), s.tracks.find((t) => t.who === 'B')?.segments.length]);
  };
  await waitFor(async () => (await files().catch(() => '')) === joined, 'take 2 lined up', 30000).catch(() => null);
  check((await files().catch(String)) === joined, 'take 2 is one lined-up file per microphone, though B reconnected: ' + (await files().catch(String)));
  // The host machine's page uploads its own tracks from its outbox like any
  // guest (2026-12-16), so it lists them too.
  check((await A.locator('#your-recordings').count()) === 1, 'host page: "Your recordings" lists its own tracks too');
  for (const [p, n] of [[A, 'A'], [B, 'B']]) {
    const seen = await waitFor(async () => { const t = await toasts(p); return t.includes('2|saved|Take 2 saved') && t[t.length - 1] === 'gone' ? t : null; },
      n + ' told take 2 saved, then the note goes', 20000).catch(() => null);
    check(!!seen, n + ': "Take 2 saved" once take 2 is saved, then the note goes: ' + JSON.stringify(seen || await toasts(p)));
  }
  const del = await waitFor(async () => (await mine(B)).find((r) => r.name === seg1Name && r.state === 'delivered'),
    'B lists its first segment as delivered', 15000).catch(() => null);
  check(!!del, 'B: "Your recordings" shows ' + seg1Name + ' delivered to the host (removed here)');
  check((await mine(B)).every((r) => r.state === 'delivered'), 'B: every recording delivered after the sync');

  // A producer on another device: same takes, no host path.
  await personAction(A, 'B', 'grant');
  const seen = await waitFor(async () => { const r = await rows(B, 2); return done(r) ? r : null; },
    'B, made producer, sees take 2', 15000).catch(() => null);
  check(!!seen, 'remote producer B sees take 2\'s tracks and their states');
  await sleep(1000);
  check((await B.locator('#recordings-folder').count()) === 0 && (await B.locator('#open-folder').count()) === 0,
    'remote producer B is not told the host\'s folder path');
  await personAction(A, 'B', 'grant');
  await waitFor(async () => (await B.locator('#take-start').count()) === 0, 'B no longer a producer', 10000);
}
