import { text, waitFor, check, sleep } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// A microphone that gives no sound (walkthrough, 2026-12-23): muted on its
// own switch, it recorded an hour of silence and nothing in the call said so.
// The page's microphone is a real stream from an oscillator behind a gain.
const gainMic = () => {
  const real = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
  const gains = [];
  window.__micGain = (v) => { window.__micGainNow = v; for (const g of gains) g.gain.value = v; };
  navigator.mediaDevices.getUserMedia = async (c) => {
    const s = await real(c);
    if (!c || !c.audio) return s;
    const ctx = new AudioContext({ sampleRate: 48000 });
    const [osc, gain, out] = [ctx.createOscillator(), ctx.createGain(), ctx.createMediaStreamDestination()];
    gain.gain.value = window.__micGainNow ?? 0;
    osc.connect(gain).connect(out);
    osc.start();
    gains.push(gain);
    return new MediaStream([out.stream.getAudioTracks()[0], ...s.getVideoTracks()]);
  };
};

export async function silentMicChecks() {
  const { HTTP, link } = await ownHost('silentmic', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const P = await openGuest('SP', [], HTTP, undefined, 'Pat', '&room=silentmic');
  const G = await openGuest('SG', [], base, (ctx) => ctx.addInitScript(gainMic), 'Gus', '#' + frag);
  for (const p of [P, G]) await p.click('#join');
  for (const p of [P, G]) await waitFor(async () => (await text(p, '#participant')).length > 0, 'silentmic: joined', 40000);
  const banner = (p) => p.locator('#silent-mic').innerText({ timeout: 300 }).catch(() => '');
  const rollup = () => text(P, '#track-rollup').catch(() => '');

  const told = await waitFor(async () => /No sound from/.test(await banner(G)), 'the guest is told', 25000).catch(() => false);
  check(told, 'a guest whose microphone gives nothing is told before any take: ' + await banner(G));
  check(!(await banner(P)), 'and nobody whose microphone works is');
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  const seen = await waitFor(async () => (await rollup()) === '2 of 2 recording, 1 silent', 'the producer sees it', 20000).catch(() => false);
  check(seen, 'the producer sees one silent track: ' + await rollup());
  check((await P.locator('.tile-track[data-state="silent"]').innerText().catch(() => '')).includes('No sound'), 'on that guest\x27s tile');
  check(/recording silence/.test(await banner(G)), 'the guest reads that their track records silence');

  await G.evaluate(() => window.__micGain(0.3));
  const clear = await waitFor(async () => !(await banner(G)) && (await rollup()) === '2 of 2 recording', 'sound clears it', 15000).catch(() => false);
  check(clear, 'once it gives sound, both notes go: ' + await rollup());

  // Turned up until it is cut off: the same places say so.
  // Muted, and talking: only the page can tell them.
  const talks = (p) => p.locator('#muted-talking').innerText({ timeout: 300 }).catch(() => '');
  await P.click('#mute'); // Pat's beeps would count as the others talking.
  await G.click('#mute');
  const said = await waitFor(async () => /You're muted/.test(await talks(G)), 'talking while muted is told', 15000).catch(() => false);
  check(said, 'someone who talks while muted is told the others cannot hear them: ' + await talks(G));
  await G.click('#muted-talking-unmute');
  check(await waitFor(async () => !(await talks(G)) && (await text(G, '.dock')).includes('Mute'), 'unmuted', 5000).catch(() => false), 'its Unmute button unmutes');
  await P.click('#mute');
  await G.evaluate(() => window.__micGain(3));
  const loud = (p) => p.locator('#loud-mic').innerText({ timeout: 300 }).catch(() => '');
  const hot = await waitFor(async () => /too loud/.test(await loud(G)) && (await rollup()) === '2 of 2 recording, 1 too loud', 'too loud is told', 15000).catch(() => false);
  check(hot, 'a microphone that distorts is told to its guest and the producer: ' + await loud(G) + ' / ' + await rollup());
  check((await P.locator('.tile-track[data-state="clipping"]').innerText().catch(() => '')).includes('Too loud'), 'on that guest\x27s tile');
  await G.evaluate(() => window.__micGain(0.3));
  const calm = await waitFor(async () => !(await loud(G)) && (await rollup()) === '2 of 2 recording', 'turning it down clears it', 35000).catch(() => false);
  check(calm, 'turned down, both notes go: ' + await rollup());
  await G.click('#devices');
  await waitFor(async () => Number(await G.getAttribute('#dev-recorded [data-source="mic"] [role="meter"]', 'aria-valuenow')) > 50, 'its meter moves', 5000);
  check(true, 'the Devices dialog shows the level of what is recorded');

  // Removing a backup mid-take leaves the dialog open and says it is kept,
  // and its finished track is not something to act on yet.
  await P.click('#devices');
  await P.click('#dev-backup-add');
  await waitFor(async () => (await P.locator('#dev-recorded [data-source="mic-2"][data-state="recording"]').count()) === 1, 'the backup records', 15000);
  await sleep(1500);
  await P.click('.dev-remove');
  await waitFor(async () => (await P.locator('#dev-recorded [data-source="mic-2"]').count()) === 0, 'the backup goes', 15000);
  check(await P.isVisible('#devices-dialog') && /What it recorded is kept/.test(await text(P, '#dev-status')),
    'removing a backup keeps the dialog open and says what it recorded is kept');
  await sleep(1500);
  check(await P.isHidden('#sync-banner'), 'a track finished mid-take raises no delivery banner');
  await P.click('#devices-close');
  await P.click('#take-stop');
}
