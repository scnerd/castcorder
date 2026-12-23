import { text, waitFor, check } from './helpers.mjs';
import { openGuest } from './guest.mjs';
import { ownHost } from './ownhost.mjs';

// A camera that opens while the page is connecting reaches the others. Here
// it opens as the page dials the rendezvous: after the connection attempt
// began, before it has a video sender. It used to go on neither the offer nor
// the sender, so the guest saw their own picture and everyone else a black
// tile (walkthrough, 2026-12-23: two of three guests).
export async function lateCameraChecks() {
  const { HTTP, link } = await ownHost('latecamera', { rendezvous: true, args: ['--open'] });
  const [base, frag] = link.split('/#');
  const P = await openGuest('LP', [], HTTP, undefined, 'Pat', '&room=latecamera');
  await P.click('#join');
  await waitFor(async () => (await text(P, '#participant')).length > 0, 'latecamera: P joined', 30000);
  const G = await openGuest('LG', [], base, (c) => c.addInitScript(() => {
    let dialled;
    const dial = new Promise((r) => { dialled = r; });
    const gum = MediaDevices.prototype.getUserMedia;
    MediaDevices.prototype.getUserMedia = async function (cons) {
      // The page's first try waits 8 s for the camera, then dials without it.
      if (cons && cons.video) await dial;
      return gum.call(this, cons);
    };
    const WS = window.WebSocket;
    window.WebSocket = class extends WS {
      constructor(...a) { super(...a); if (window.__joining) dialled(); }
      // Held until the camera is on, so the order is the same on any machine.
      set onopen(f) {
        super.onopen = async (e) => {
          const on = () => document.querySelector('#self-video')?.srcObject;
          for (let i = 0; window.__joining && !on() && i < 100; i++) await new Promise((r) => setTimeout(r, 50));
          f.call(this, e);
        };
      }
      get onopen() { return super.onopen; }
    };
  }), 'Gus', '#' + frag);
  await G.evaluate(() => { window.__joining = true; });
  await G.click('#join');
  await waitFor(async () => (await text(G, '#participant')).length > 0, 'latecamera: G joined', 40000);
  const seen = () => P.evaluate(() => [...document.querySelectorAll('.stage .tile')]
    .filter((t) => t.innerText.includes('Gus')).some((t) => (t.querySelector('video')?.videoWidth || 0) > 0));
  const ok = await waitFor(seen, 'P sees G', 15000).catch(() => false);
  check(ok, 'a camera that opens while the page connects is seen by the others');
}
