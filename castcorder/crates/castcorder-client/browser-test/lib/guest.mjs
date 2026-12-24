import { join } from 'node:path';
import { ctx as run } from './ctx.mjs';
import { check } from './helpers.mjs';

const FIREFOX_PREFS = {
  'media.navigator.streams.fake': true,
  'media.navigator.permission.disabled': true,
  // ICE and autoplay stay at Firefox's defaults, as on the owner's machine.
  // Automated runs stay silent: every output is scaled to 0 while the output
  // stream itself keeps running (the AudioWorklet's render clock needs it).
  'media.volume_scale': '0.0',
};

// Wide enough that a producer's People panel opens by itself beside the
// Transcript panel, as the sections expect.
const WIDE = { width: 1600, height: 900 };

// `display`: the display name joined with (default `name`); the host's
// stream ids carry it with only letters and digits kept. `device`: Playwright
// context options for a phone (user agent, viewport, isMobile, hasTouch;
// Chromium only, see lib/mobile.mjs).
export async function openGuest(name, extraArgs, base, setup, display = name, query = '', device = {}) {
  const { MODE, BASE_ARGS, host, logs, browsers, chromium, firefox } = run;
  logs[name] = logs[name] || [];
  let browser, ctx;
  if (MODE === 'firefox') {
    // A on 1000 Hz, every other guest on one shared 1500 Hz tone on purpose:
    // P and G in rooms.mjs record bit-identical takes (one content root),
    // and each must still land under its own name (cast-rxd).
    const tone = name === 'A' ? 1000 : 1500;
    const prefs = { ...FIREFOX_PREFS, 'media.navigator.audio.fake_frequency': tone };
    browser = await firefox.launch({ headless: true, firefoxUserPrefs: prefs });
    ctx = await browser.newContext({ viewport: WIDE, ignoreHTTPSErrors: true });
  } else {
    browser = await chromium.launch({ headless: true, args: [...BASE_ARGS, ...extraArgs] });
    ctx = await browser.newContext({ viewport: WIDE, ...device, permissions: ['microphone', 'camera', 'clipboard-read', 'clipboard-write'], ignoreHTTPSErrors: true });
  }
  browsers.push(browser);
  if (MODE === 'fallback') {
    // A browser without MediaStreamTrackProcessor on window (Firefox, Safari,
    // or a Chrome that exposes it in workers only).
    await ctx.addInitScript(() => { delete window.MediaStreamTrackProcessor; });
  }
  // Instrumentation, not a mock: the real objects the app creates are kept so
  // the test can check them after Leave and cut a connection.
  await ctx.addInitScript(() => {
    const tracks = window.__tracks = [];
    const ctxs = window.__audioContexts = [];
    const pcs = window.__pcs = [];
    const gum = MediaDevices.prototype.getUserMedia;
    MediaDevices.prototype.getUserMedia = async function (...a) {
      const st = await gum.apply(this, a);
      for (const t of st.getTracks()) if (!tracks.includes(t)) tracks.push(t);
      return st;
    };
    // Every track the app reads from a stream, too (whatever created it).
    for (const m of ['getTracks', 'getAudioTracks', 'getVideoTracks']) {
      const f = MediaStream.prototype[m];
      MediaStream.prototype[m] = function () {
        const r = f.call(this);
        for (const t of r) if (!tracks.includes(t)) tracks.push(t);
        return r;
      };
    }
    const clone = MediaStreamTrack.prototype.clone;
    MediaStreamTrack.prototype.clone = function () { const t = clone.call(this); tracks.push(t); return t; };
    const AC = window.AudioContext;
    window.AudioContext = class extends AC { constructor(...a) { super(...a); ctxs.push(this); } };
    const PC = window.RTCPeerConnection;
    window.RTCPeerConnection = class extends PC { constructor(...a) { super(...a); pcs.push(this); } };
    // What each click landed on, in the guest's log: a click that missed its
    // button (cast-9n7: the lobby moved Join from under it) shows here.
    document.addEventListener('click', (e) => {
      const t = e.target;
      console.log('[click] ' + t.tagName + (t.id ? '#' + t.id : '') + (typeof t.className === 'string' && t.className ? '.' + t.className.split(' ').join('.') : '')
        + ' at ' + e.clientX + ',' + e.clientY);
    }, true);
  });
  if (setup) await setup(ctx);
  const page = await ctx.newPage();
  page.on('console', (m) => logs[name].push(m.text()));
  page.on('pageerror', (e) => logs[name].push('[pageerror] ' + e.message));
  // `base` may end in `#lan.<secret>` (see withLan): the fragment goes last.
  const [origin, frag] = base.split('#');
  await page.goto(origin + '/?name=' + encodeURIComponent(display) + query + (frag && !query.includes('#') ? '#' + frag : ''));
  await page.waitForSelector('#join', { state: 'attached' });
  return page;
}
