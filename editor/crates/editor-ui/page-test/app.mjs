// Starts the real app behind the page with made-up recordings, and a browser to drive it with.
import { spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
const { chromium } = createRequire(import.meta.url)("playwright");

const here = dirname(fileURLToPath(import.meta.url));
const pictures = process.argv[2];
export const RATE = 16000;

// A track of tones where someone speaks. Ums are a lower tone, so they can be told apart later. No
// transcript has "~", which is a rustle, or "(laugh)".
function record(recordings, name, seconds, said) {
  const n = seconds * RATE;
  const wav = Buffer.alloc(44 + n * 2);
  wav.write("RIFF", 0);
  wav.writeUInt32LE(36 + n * 2, 4);
  wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(RATE, 24);
  wav.writeUInt32LE(RATE * 2, 28);
  wav.writeUInt16LE(2, 32);
  wav.writeUInt16LE(16, 34);
  wav.write("data", 36);
  wav.writeUInt32LE(n * 2, 40);
  let next = 0;
  for (let i = 0; i < n; i++) {
    const t = i / RATE;
    while (said[next]?.[2] <= t) next++;
    const now = said[next]?.[1] <= t ? said[next] : null;
    const level = now ? 0.3 : 0.0005;
    const pitch = now?.[0] === "um" ? 110 : 330;
    const wave = now?.[0] === "~" ? Math.random() * 1.2 - 0.6 : Math.sin(2 * Math.PI * pitch * t);
    wav.writeInt16LE(Math.round(level * wave * 32767), 44 + i * 2);
  }
  writeFileSync(join(recordings, `${name}.wav`), wav);
  const words = said.filter(([text]) => !["~", "(laugh)"].includes(text)).map(([text, start, end]) => ({ text, start, end, confidence: 0.9 }));
  writeFileSync(join(recordings, `${name}.json`), JSON.stringify(words));
}
// Opens the page. `tracks` has what everyone says, by name: `[text, start, end]`. Unless `finding`
// is false, the episode is opened and its cuts are found.
export async function open(episode, seconds, tracks, finding = true) {
  const folder = mkdtempSync(join(tmpdir(), "editor-page-"));
  const recordings = join(folder, episode);
  mkdirSync(recordings);
  for (const [name, said] of Object.entries(tracks)) record(recordings, name, seconds, said);
  const server = spawn(
    process.env.EDITOR_SERVE || join(here, "../../../target/debug/examples/serve"),
    ["0", join(folder, "app"), recordings],
    { stdio: ["ignore", "pipe", "inherit"] },
  );
  const address = await new Promise((done, fail) => {
    server.stdout.once("data", (line) => done(String(line).trim()));
    server.once("exit", (code) => fail(new Error(`serve stopped with ${code}`)));
  });
  const browser = await chromium.launch({ args: ["--autoplay-policy=no-user-gesture-required"] });
  const page = await browser.newPage({ viewport: { width: 1280, height: 860 } });
  page.setDefaultTimeout(10000);
  const wrong = [];
  page.on("pageerror", (e) => wrong.push(e.message));
  const shot = async (name) => {
    if (pictures) await page.screenshot({ path: join(pictures, `${name}.png`) });
  };
  const ok = (what) => console.log(`ok   ${what}`);
  const ask = async (call, input) => {
    const query = input === undefined ? "" : `?${encodeURIComponent(JSON.stringify(input))}`;
    return (await fetch(`${address}/api/${call}${query}`)).json();
  };
  const project = async () => (await ask("state")).project;
  // Buttons are off while a cut loads, and answers are saved before the next cut shows.
  const until = async (check, what, seconds = 5) => {
    for (let i = 0; i < seconds * 20; i++) {
      if (await check()) return;
      await new Promise((done) => setTimeout(done, 50));
    }
    throw new Error(`gave up waiting: ${what}`);
  };
  // Every word that lit up since the last time this was asked. One can be over in a moment.
  const lit = () => page.evaluate(() => self.lit.splice(0));
  await page.addInitScript(() => {
    self.lit = [];
    new MutationObserver((all) => {
      for (const { target } of all)
        if (target.matches(".word.now") && self.lit.at(-1) !== target.textContent) self.lit.push(target.textContent);
    }).observe(document, { subtree: true, attributeFilter: ["class"] });
  });
  await page.goto(address);
  if (finding) {
    await ask("open", [recordings]);
    await page.reload();
    await page.getByRole("button", { name: "Find cuts" }).click();
  }
  // Runs the test, and cleans up whatever happens.
  const run = async (test) => {
    try {
      await test();
    } catch (error) {
      await shot("failed");
      const said = await page.textContent("#say").catch(() => "");
      console.log(`FAIL ${error.stack}\nlast said: ${said}`);
      process.exitCode = 1;
    }
    if (wrong.length) {
      console.log(`FAIL errors on the page: ${JSON.stringify(wrong)}`);
      process.exitCode = 1;
    }
    await browser.close();
    server.kill();
    rmSync(folder, { recursive: true, force: true });
  };
  return { page, lit, ok, shot, ask, project, until, folder, recordings, run };
}
