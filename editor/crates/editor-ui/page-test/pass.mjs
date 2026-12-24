// Drives the real page and the real app behind it in Chromium: open, set up, a whole fast pass
// with sound, and the handoff. Only Whisper is left out: the words come from a file.
//
// node pass.mjs [SCREENSHOT_FOLDER]   (after `cargo build --example serve -p editor-ui`)
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
const { chromium } = createRequire(import.meta.url)("playwright");

const here = dirname(fileURLToPath(import.meta.url));
const pictures = process.argv[2];
const RATE = 16000;
const folder = mkdtempSync(join(tmpdir(), "editor-page-"));
const recordings = join(folder, "Bread 12");
mkdirSync(recordings);

// A track of tones where someone speaks. Ums are a lower tone, so they can be told apart later.
function record(name, seconds, said) {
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
  for (let i = 0; i < n; i++) {
    const t = i / RATE;
    const now = said.find(([, a, b]) => t >= a && t < b);
    const level = now ? 0.3 : 0.0005;
    const pitch = now?.[0] === "um" ? 110 : 330;
    wav.writeInt16LE(Math.round(level * Math.sin(2 * Math.PI * pitch * t) * 32767), 44 + i * 2);
  }
  writeFileSync(join(recordings, `${name}.wav`), wav);
  const words = said.map(([text, start, end]) => ({ text, start, end, confidence: 0.9 }));
  writeFileSync(join(recordings, `${name}.json`), JSON.stringify(words));
}
const ann = [];
for (let i = 0; i < 9; i++) {
  const t = 1 + i * 4;
  ann.push([`word${i}`, t, t + 1], ["um", t + 1.6, t + 2], [`then${i}`, t + 2.6, t + 3.4]);
}
const LONG = 60;
record("Ann", LONG, ann);
record("Ben", LONG, [
  ["yes", 38.2, 39],
  ["and", 44, 45],
  ["bye", 50, 58],
]);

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
const until = async (check, what) => {
  for (let i = 0; i < 100; i++) {
    if (await check()) return;
    await new Promise((done) => setTimeout(done, 50));
  }
  throw new Error(`gave up waiting: ${what}`);
};
const answered = async (n) =>
  until(async () => {
    const { cuts } = await project();
    return cuts.filter((c) => c.decision !== "open").length === n;
  }, `${n} answers`);

try {
  await page.goto(address);
  await page.getByRole("button", { name: "Open recordings" }).click();
  await page.fill("#path", join(folder, "nothing.wav"));
  await page.keyboard.press("Enter");
  await page.waitForSelector("#say:not([hidden])");
  ok("a file that is not there is explained, not a dead end");
  await page.fill("#path", recordings);
  await page.keyboard.press("Enter");
  await page.waitForSelector("#name");
  assert.equal(await page.inputValue("#name"), "Bread 12");
  await page.fill("#show", "The bread show");
  await page.locator("#show").blur();
  await until(async () => (await project()).show === "The bread show", "the show");
  await page.waitForSelector("#name");
  await shot("setup");
  await page.getByRole("button", { name: "Find cuts" }).click();
  await page.waitForSelector("#wave");
  const found = (await project()).cuts;
  const ums = found.filter((c) => c.kind === "um").length;
  assert.equal(ums, 9);
  assert.ok(found.length > ums, "long pauses are found too");
  ok(`${ums} ums and ${found.length - ums} pauses are proposed`);

  // Record what reaches the speakers, by which half of the pass it was.
  await page.evaluate(() => {
    self.heard = [];
    const start = AudioBufferSourceNode.prototype.start;
    AudioBufferSourceNode.prototype.start = function (...args) {
      const data = this.buffer.getChannelData(0);
      const rate = this.buffer.sampleRate;
      // How much of the um's low tone is in it.
      const tone = (pitch) => {
        let [x, y] = [0, 0];
        data.forEach((s, i) => {
          x += s * Math.cos((2 * Math.PI * pitch * i) / rate);
          y += s * Math.sin((2 * Math.PI * pitch * i) / rate);
        });
        return Math.hypot(x, y) / rate;
      };
      self.heard.push({ seconds: data.length / rate, um: tone(110), word: tone(330) });
      return start.apply(this, args);
    };
  });
  await page.getByRole("button", { name: "Start the pass" }).click();
  await until(() => page.evaluate(() => self.heard.length === 2), "before and after to play");
  const [before, after] = await page.evaluate(() => self.heard);
  const first = found[0].cut;
  assert.ok(before.um > 0.03 && after.um < before.um / 20, JSON.stringify([before, after]));
  assert.ok(after.word > 0.03, "the words around it stay");
  assert.ok(Math.abs(before.seconds - after.seconds - (first.cut_in - first.cut_out)) < 0.001);
  ok("the um is heard before the cut and gone after it");
  await shot("pass");

  // Drag the cut-in a little later; what is on screen is what gets accepted (D2).
  const box = await page.locator("#wave").boundingBox();
  const range = await page.evaluate(async () => {
    const { state } = await import("/app.js");
    const c = state.project.cuts[0];
    const beside = state.preferences.around + 0.35;
    return [
      Math.max(0, Math.min(c.was.cut_out - beside, c.gap[0] - 0.25)),
      Math.max(c.was.cut_in + beside, c.gap[1] + 0.25),
    ];
  });
  const x = (t) => box.x + ((t - range[0]) / (range[1] - range[0])) * box.width;
  const y = box.y + 120;
  await page.mouse.move(x(first.cut_in), y);
  await page.mouse.down();
  await page.mouse.move(x(first.cut_in + 0.1), y, { steps: 4 });
  await page.mouse.up();
  await until(async () => {
    const now = (await project()).cuts[0].cut;
    return Math.abs(now.cut_in - first.cut_in - 0.1) < 0.01 && now.cut_out === first.cut_out;
  }, "the drag to be saved");
  ok("the cut-in can be dragged on the waveform");
  const dragged = (await project()).cuts[0].cut;
  await page.keyboard.press("Enter");
  await answered(1);
  const kept = (await project()).cuts[0];
  assert.deepEqual([kept.decision, kept.cut], ["accepted", dragged]);
  ok("accept keeps the edit as it is on screen");

  await page.keyboard.press("m");
  await page.waitForSelector("#note:not([hidden])");
  await page.fill("#note", "ask Ben");
  await page.keyboard.press("Tab");
  await until(async () => (await project()).cuts.some((c) => c.marker === "ask Ben"), "the note");
  await page.locator("#rej").click();
  await answered(2);
  const marked = (await project()).cuts.find((c) => c.marker === "ask Ben");
  assert.equal(marked.decision, "rejected");
  ok("a rejected cut can carry a marker with a note");

  await page.keyboard.press("z");
  await answered(1);
  await page.keyboard.press("Enter");
  await answered(2);
  ok("undo takes back the last answer");

  // Closing and coming back loses nothing.
  await page.getByRole("button", { name: "Close" }).click();
  await page.getByRole("button", { name: /Bread 12/ }).click();
  await page.waitForSelector("#wave");
  assert.match(await page.textContent("#tally"), /^2 accepted, 0 rejected/);
  assert.match(await page.textContent("#where"), /^Cut 3 of/);
  ok("an episode goes on where it was left");

  for (let n = 3; !(await project()).offer; n++) {
    assert.ok(n < found.length, "an offer should have come by now");
    await page.keyboard.press("Enter");
    await answered(n);
  }
  await page.waitForSelector("#offer:not([hidden])");
  await shot("offer");
  const { offer } = await project();
  const kinds = (await project()).cuts.filter((c) => offer.ids.includes(c.id)).map((c) => c.kind);
  assert.deepEqual([offer.ids.length, ...new Set(kinds)], [ums - offer.answers, "um"]);
  const done = (await project()).cuts.filter((c) => c.decision !== "open").length;
  await page.click("#yes");
  await answered(done + offer.ids.length);
  assert.equal((await project()).cuts.filter((c) => c.unheard).length, offer.ids.length);
  ok(`after ${offer.answers} equal answers it offers to answer ${offer.ids.length} more unheard`);

  // Other settings leave what was answered alone (D4).
  const settled = JSON.stringify((await project()).cuts.filter((c) => c.decision !== "open"));
  await page.getByRole("button", { name: "Settings" }).click();
  await page.fill('[name="pauses.leave"]', "0.5");
  await page.locator('[name="pauses.leave"]').blur();
  await page.getByRole("button", { name: "Find cuts again" }).click();
  await page.waitForSelector("#wave", { state: "attached" });
  const now = (await project()).cuts;
  assert.equal(JSON.stringify(now.filter((c) => c.decision !== "open")), settled);
  ok("other settings find other cuts and keep the answers");

  if (await page.locator("#end").isVisible()) await page.click("#end");
  await page.waitForSelector("#write");
  await shot("done");
  await page.click("#write");
  await page.waitForSelector("#written");
  const out = join(folder, "Bread 12", "Bread 12 - tightened");
  assert.equal((await page.textContent(".path")).trim(), out);
  const length = (name) => (readFileSync(join(out, name)).length - 44) / 2 / RATE;
  const gone = now
    .filter((c) => c.decision === "accepted")
    .reduce((t, c) => t + c.cut.cut_in - c.cut.cut_out, 0);
  assert.ok(Math.abs(length("Ann - edited.wav") - (LONG - gone)) < 0.01);
  assert.equal(length("Ann - edited.wav"), length("Ben - edited.wav"));
  assert.ok(existsSync(join(out, "Markers (Audacity labels).txt")));
  ok("the edited tracks are written, all as long as they should be");
  await shot("written");

  await page.setViewportSize({ width: 390, height: 780 });
  await page.locator("#done li button").first().click();
  const wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
  assert.ok(wide <= 0, `the page is ${wide} px too wide`);
  await shot("narrow");
  assert.deepEqual(wrong, []);
  ok("no errors on the page, and it fits a narrow window");
} catch (error) {
  await shot("failed");
  console.log("last said:", await page.textContent("#say"), await page.evaluate(() => [...document.querySelectorAll("input")].filter((i) => !i.validity.valid).map((i) => `${i.name} ${i.validationMessage}`)));
  console.log(`FAIL ${error.stack}\npage errors: ${JSON.stringify(wrong)}`);
  process.exitCode = 1;
} finally {
  await browser.close();
  server.kill();
  rmSync(folder, { recursive: true, force: true });
}
