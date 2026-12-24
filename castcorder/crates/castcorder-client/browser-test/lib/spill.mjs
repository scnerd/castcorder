import { text, waitFor, check, sleep } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// A guest without headphones (walkthrough, 2026-12-23): the call cancels the
// echo, so nobody hears it, but their raw track holds everybody else. Pat
// talks (noise in syllables and pauses). Gus's microphone is a simulated
// room: what his page's audio elements play, late and quieter, over a little
// noise of its own.
const talker = () => {
  const real = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
  navigator.mediaDevices.getUserMedia = async (c) => {
    const s = await real(c);
    if (!c || !c.audio) return s;
    const ctx = new AudioContext({ sampleRate: 48000 });
    const buf = ctx.createBuffer(1, 48000 * 37, 48000);
    const d = buf.getChannelData(0);
    let seed = 12345;
    const rnd = (a, b) => { seed = (seed * 1103515245 + 12345) % 2147483648; return a + (b - a) * (seed / 2147483648); };
    for (let i = 0; i < d.length;) {
      for (let k = Math.floor(rnd(4, 14)); k > 0 && i < d.length; k--) {
        const [level, end] = [rnd(0.1, 0.5), i + rnd(0.1, 0.25) * 48000];
        for (; i < end && i < d.length; i++) d[i] = level * rnd(-1, 1);
        i += Math.floor(rnd(0, 0.1) * 48000);
      }
      i += Math.floor(rnd(0.4, 1.5) * 48000);
    }
    const [src, out] = [ctx.createBufferSource(), ctx.createMediaStreamDestination()];
    src.buffer = buf;
    src.loop = true;
    src.connect(out);
    src.start();
    return new MediaStream([out.stream.getAudioTracks()[0], ...s.getVideoTracks()]);
  };
};
const room = () => {
  const real = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
  const speakers = [];
  window.__speakers = (v) => { for (const g of speakers) g.gain.value = v; };
  navigator.mediaDevices.getUserMedia = async (c) => {
    const s = await real(c);
    if (!c || !c.audio) return s;
    const ctx = new AudioContext({ sampleRate: 48000 });
    const [air, volume, out] = [ctx.createDelay(1), ctx.createGain(), ctx.createMediaStreamDestination()];
    air.delayTime.value = 0.15;
    volume.gain.value = 0.3;
    speakers.push(volume);
    air.connect(volume).connect(out);
    const hiss = ctx.createBuffer(1, 48000, 48000);
    hiss.getChannelData(0).forEach((_, i, d) => { d[i] = (Math.random() - 0.5) * 0.004; });
    const own = ctx.createBufferSource();
    own.buffer = hiss;
    own.loop = true;
    own.connect(out);
    own.start();
    const heard = new Set();
    setInterval(() => {
      for (const el of document.querySelectorAll('audio')) {
        const st = el.srcObject;
        if (st && st.getAudioTracks().length && !heard.has(st)) {
          heard.add(st);
          ctx.createMediaStreamSource(st).connect(air);
        }
      }
    }, 300);
    return new MediaStream([out.stream.getAudioTracks()[0], ...s.getVideoTracks()]);
  };
  // A busy computer: the page hangs for a moment now and then.
  setInterval(() => { for (const until = performance.now() + 400; performance.now() < until;); }, 12000);
};

export async function spillChecks() {
  const { HTTP, link } = await ownHost('spill', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.replace('127.0.0.1', 'guest.localhost').split('/#');
  const P = await openGuest('WP', [], HTTP, (ctx) => ctx.addInitScript(talker), 'Pat', '&room=spill');
  const G = await openGuest('WG', [], base, (ctx) => ctx.addInitScript(room), 'Gus', '#' + frag);
  check(/Wear headphones/.test(await text(G, '.lobby-form')), 'the lobby asks for headphones');
  for (const p of [P, G]) await p.click('#join');
  for (const p of [P, G]) await waitFor(async () => (await text(p, '#participant')).length > 0, 'spill: joined', 40000);
  await waitFor(async () => P.isEnabled('#take-start'), 'P can start a take', 30000);
  await P.click('#take-start');
  const banner = (p) => p.locator('#spill-mic').innerText({ timeout: 300 }).catch(() => '');
  const rollup = () => text(P, '#track-rollup').catch(() => '');
  const told = await waitFor(async () => /picks up the others/.test(await banner(G)), 'the guest is told', 70000).catch(() => false);
  check(told, 'a guest on speakers is told that the others are in their recording: ' + await banner(G));
  const seen = await waitFor(async () => (await rollup()) === '2 of 2 recording, 1 without headphones', 'the producer sees it', 5000).catch(() => false);
  check(seen, 'the producer sees whose microphone it is: ' + await rollup());
  check((await P.locator('.tile-track[data-state="spill"]').innerText().catch(() => '')).includes('Hears the others'), 'on that guest\x27s tile');
  check(!(await banner(P)), 'and nobody else is told');

  await G.evaluate(() => window.__speakers(0));
  const clear = await waitFor(async () => !(await banner(G)) && (await rollup()) === '2 of 2 recording', 'headphones clear it', 70000).catch(() => false);
  check(clear, 'with headphones on, both notes go: ' + await rollup());
  await sleep(500);
  await P.click('#take-stop');
}
