// A whole fast pass in the real page: open, set up, hear and answer the cuts, hand over.
//
// node pass.mjs [SCREENSHOT_FOLDER]   (after `cargo build --example serve -p editor-ui`)
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { RATE, open } from "./app.mjs";

const ann = [];
for (let i = 0; i < 9; i++) {
  const t = 1 + i * 4;
  ann.push([`word${i}`, t, t + 1], ["um", t + 1.6, t + 2], [`then${i}`, t + 2.6, t + 3.4]);
}
const LONG = 60;
const ben = [
  ["yes", 38.2, 39],
  ["and", 44, 45],
  ["bye", 50, 58],
];

const { page, ok, shot, project, until, folder, recordings, run } = await open(
  "Bread 12",
  LONG,
  { Ann: ann, Ben: ben },
  false,
);
// As a person would, this goes by what is on screen: a key pressed before the next cut shows is
// meant for the last one, and is dropped.
const answered = async (n) =>
  until(async () => {
    const said = await page.textContent("#tally");
    const [yes, no] = said.match(/\d+/g).map(Number);
    return yes + no === n;
  }, `${n} answers`);

await run(async () => {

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

  // Every setting is next to the timeline, and the cut on screen follows while a slider moves.
  await shot("settings");
  const shown = async () => (await project()).cuts.find((c) => c.kind === "um");
  const width = async () => (await shown()).cut.cut_in - (await shown()).cut.cut_out;
  const [id, narrow] = [(await shown()).id, await width()];
  const slider = page.getByRole("slider", { name: "Pause left where an um was" });
  await slider.focus();
  for (let i = 0; i < 6; i++) await page.keyboard.press("ArrowLeft");
  await until(async () => (await width()) > narrow + 0.1, "the cut to follow");
  assert.equal((await shown()).id, id, "it is still the same cut");
  await until(async () => (await page.inputValue("#nback")) === (await shown()).cut.cut_in.toFixed(2), "the page to follow");
  await page.locator("#tune", { hasText: "9 ums to cut" }).waitFor();
  ok("a setting shows what it does while its slider moves");
  const all = (await project()).cuts.length;
  await page.getByLabel("Shorten long pauses").uncheck();
  await page.locator("#tune", { hasText: "0 pauses to shorten" }).waitFor();
  assert.equal((await project()).cuts.length, ums);
  await page.keyboard.press("z");
  await until(async () => (await project()).cuts.length === all && (await width()) === narrow, "undo");
  await until(async () => (await page.inputValue("#joins-pause")) === "0.8", "the slider to follow");
  ok("undo takes back everything the settings did");
  await page.reload();
  await page.waitForSelector("#wave");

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
  await page.click("#again");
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

  // The line accepts what scores above it, for as long as it is there.
  const line = page.getByRole("slider", { name: "Accept ums automatically" });
  const auto = async () => (await project()).cuts.filter((c) => c.auto).length;
  const open = async () => (await project()).cuts.filter((c) => c.decision === "open" && !c.auto).length;
  assert.equal(await auto(), 0);
  const waiting = await open();
  await line.focus();
  await page.keyboard.press("Home");
  await until(async () => (await auto()) === ums - 2, "the ums to be accepted");
  await page.locator("#tally", { hasText: `2 accepted, ${ums - 2} automatically` }).waitFor();
  assert.equal(await open(), waiting - (ums - 2));
  await shot("line");
  await page.keyboard.press("End");
  await until(async () => (await auto()) === 0, "them to be open again");
  assert.equal(await open(), waiting);
  ok("a line accepts what scores above it, and gives it back when it is moved again");

  assert.equal((await project()).auto.um.missing, 57, "two of the 59 that it takes");
  assert.equal(await page.getByText("until a line can be suggested").count(), 0, "there are not that many");
  await line.focus();
  await page.keyboard.press("Home");
  await until(async () => (await auto()) > 0, "some to be automatic");
  await until(async () => (await page.locator("#tab-cuts span").textContent()) === `${await open()} to go`, "the count");
  const earlier = (await project()).cuts;
  // They are skipped, and can be gone through by themselves.
  await page.keyboard.press("Enter");
  await until(async () => (await project()).cuts.filter((c) => c.decision === "accepted").length > earlier.filter((c) => c.decision === "accepted").length, "the next answer");
  await page.locator("#scores").getByRole("button", { name: "Accepted automatically" }).click();
  await page.getByText("Accept or reject it to decide yourself").waitFor();
  const had = await auto();
  await page.keyboard.press("r");
  await until(async () => (await auto()) === had - 1, "the person's answer to win");
  await page.getByText("Accept or reject it to decide yourself").waitFor();
  await page.getByText("You rejected 1 above the line").waitFor();
  await shot("through");
  await page.locator("#scores").getByRole("button", { name: "Accepted automatically" }).click();
  // A dot leads to its cut.
  const dots = page.locator('[data-kind="um"] canvas');
  await dots.scrollIntoViewIfNeeded();
  const size = await dots.boundingBox();
  const was = await page.textContent("#where");
  let moved = false;
  for (let px = 4; px < size.width && !moved; px += 6) {
    await page.mouse.click(size.x + px, size.y + 53);
    moved = (await page.textContent("#where")) !== was;
  }
  assert.ok(moved, "a dot goes to its cut");
  ok("automatic cuts are skipped, can be gone through, and give way to an answer");

  // Other settings leave what was answered alone (D4).
  const settled = JSON.stringify((await project()).cuts.filter((c) => c.decision !== "open"));
  await page.click("#settings");
  await page.fill('[name="pauses.leave"]', "0.5");
  await page.locator('[name="pauses.leave"]').blur();
  await until(async () => (await project()).style.pauses.leave === 0.5, "the setting");
  const now = (await project()).cuts;
  assert.equal(JSON.stringify(now.filter((c) => c.decision !== "open")), settled);
  ok("other settings find other cuts and keep the answers");

  await page.click("#tab-write");
  await page.waitForSelector("#write");
  await shot("done");
  await page.click("#write");
  await page.waitForSelector("#written");
  const out = join(folder, "Bread 12", "Bread 12 - tightened");
  assert.equal((await page.textContent(".path")).trim(), out);
  const length = (name) => (readFileSync(join(out, name)).length - 44) / 2 / RATE;
  const gone = now
    .filter((c) => c.decision === "accepted" || c.auto)
    .reduce((t, c) => t + c.cut.cut_in - c.cut.cut_out, 0);
  assert.ok(Math.abs(length("Ann - edited.wav") - (LONG - gone)) < 0.01);
  assert.equal(length("Ann - edited.wav"), length("Ben - edited.wav"));
  assert.ok(existsSync(join(out, "Markers (Audacity labels).txt")));
  ok("the edited tracks are written, all as long as they should be");
  await shot("written");

  await page.setViewportSize({ width: 390, height: 780 });
  await page.locator("#write-up li button").first().click();
  const wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
  assert.ok(wide <= 0, `the page is ${wide} px too wide`);
  await shot("narrow");
  ok("no errors on the page, and it fits a narrow window");
});
