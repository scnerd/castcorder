// Cuts that are close enough to be heard in each other are one unit: played, judged and answered
// together. What is played is also what gets written.
//
// node units.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { RATE, open } from "./app.mjs";

const { page, ok, shot, project, until, folder, run } = await open("Bread 19", 60, {
  Ann: [
    ["one", 1, 3],
    ["um", 3.5, 3.9],
    ["so", 4.6, 5],
    ["two", 8.5, 11],
    ["um", 16, 16.4],
    ["three", 17.2, 20],
    ["um", 30, 30.4],
    ["four", 34, 40],
    ["um", 40.6, 41],
    ["a", 41.6, 41.9],
    ["um", 42.5, 42.9],
    ["b", 43.5, 43.8],
    ["um", 44.4, 44.8],
    ["c", 45.4, 45.7],
    ["um", 46.3, 46.7],
    ["d", 47.3, 47.6],
    ["um", 48.2, 48.6],
    ["five", 49.2, 58],
  ],
  Ben: [["yes", 11.5, 15.4], ["no", 21, 29.4]],
});

await run(async () => {
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  await page.click("#settings");
  const where = () => page.textContent("#where");
  const cuts = async () => (await project()).cuts;
  const decided = async () => (await cuts()).map((c) => c.decision[0]).join("");
  const all = (await cuts()).length;
  assert.match(await where(), new RegExp(`^Cuts 1 and 2 of ${all}: Ann, um and Pause of 3\\.\\d s`));
  assert.equal(await page.locator("#several input").count(), 2);
  await shot("unit");
  // Whisper stretches words over silence: the time of the next one may lie in the cut as well.
  await page.evaluate(async () => {
    const [pass, { state }] = [await import("/pass.js"), await import("/app.js")];
    const [c] = state.project.cuts;
    const words = [[0, "one", 1, 3], [0, "Um,", 3, c.was.cut_out + 0.1], [0, "I'm", c.was.cut_out + 0.1, c.was.cut_in - 0.05]];
    self.goes = pass.goes(c, words).map((w) => w[1]);
  });
  assert.deepEqual(await page.evaluate(() => self.goes), ["Um,"]);
  await page.setViewportSize({ width: 1000, height: 680 });
  await until(() => page.evaluate(() => {
    const side = document.getElementById("side");
    return side.scrollHeight <= side.clientHeight;
  }), "it to fit the smallest window");
  await shot("unit-small");
  await page.setViewportSize({ width: 1280, height: 860 });

  // What reaches the speakers.
  await page.evaluate(() => {
    self.heard = [];
    const start = AudioBufferSourceNode.prototype.start;
    AudioBufferSourceNode.prototype.start = function (...args) {
      self.heard.push([...this.buffer.getChannelData(0)]);
      return start.apply(this, args);
    };
  });
  const played = async (key, n = 1) => {
    await page.evaluate(() => (self.heard = []));
    await page.keyboard.press(key);
    await until(() => page.evaluate((n) => self.heard.length === n, n), "it to play", 12);
    return page.evaluate(() => self.heard);
  };
  const [um, pause] = (await cuts()).map((c) => c.cut.cut_in - c.cut.cut_out);
  const seconds = (sound) => sound.length / RATE;
  const [before, both] = await played("Space", 2);
  assert.ok(Math.abs(seconds(before) - seconds(both) - um - pause) < 0.001);
  ok("an um and a pause near it are one unit, played before and after both cuts");

  // Without the pause, and with it again.
  await page.evaluate(() => (self.heard = []));
  await page.locator("#several input").nth(1).uncheck();
  await until(() => page.evaluate(() => self.heard.length === 1), "it to play without");
  const [one] = await page.evaluate(() => self.heard);
  assert.ok(Math.abs(seconds(before) - seconds(one) - um) < 0.001);
  await shot("unit-one");
  const [again] = await played("x");
  assert.equal(again.length, both.length);
  await page.keyboard.press("ArrowUp");
  await until(async () => (await page.inputValue("#nout")) === (await cuts())[0].cut.cut_out.toFixed(2), "the um's numbers");
  await page.keyboard.press("ArrowDown");
  await until(async () => (await page.inputValue("#nout")) === (await cuts())[1].cut.cut_out.toFixed(2), "the pause's");
  ok("each cut in a unit can be left out, and worked on");

  // Accepting takes what is on screen.
  await page.keyboard.press("Enter");
  await until(async () => (await decided()).startsWith("aao"), "both to be accepted");
  await page.keyboard.press("z");
  await until(async () => (await decided()).startsWith("ooo"), "undo to take both back");
  await until(async () => /^Cuts 1 and 2/.test(await where()), "them to be shown again");
  await page.locator("#several input").nth(1).uncheck();
  await page.keyboard.press("Enter");
  await until(async () => (await decided()).startsWith("aro"), "the um only");
  await until(async () => !/^Cuts 1 and 2/.test(await where()), "the next one");
  await page.keyboard.press("ArrowLeft");
  await until(async () => /^Cuts 1 and 2/.test(await where()), "it to be gone back to");
  assert.equal(await page.locator("#several input").nth(1).isChecked(), false);
  await page.locator("#several input").nth(1).check();
  await page.keyboard.press("Enter");
  await until(async () => (await decided()).startsWith("aao"), "both after all");
  ok("accepting takes the ones that are not left out, and is undone as one");

  // A long row is parted, and what was accepted beside a unit is heard in it.
  const row = (await cuts()).filter((c) => c.cut.cut_out > 40 && c.kind === "um").length;
  assert.equal(row, 5);
  for (let i = 0; !/^Cuts .* to /.test(await where()) && i < all; i++) {
    const was = await where();
    await page.keyboard.press("ArrowRight");
    await until(async () => (await where()) !== was, "the next one");
  }
  assert.ok((await page.locator("#several input").count()) <= 4);
  await shot("unit-row");
  await page.keyboard.press("Space");
  ok("a long row of cuts is parted");
  for (let i = 0; (await decided()).includes("o") && i < all; i++) {
    const was = await decided();
    await page.keyboard.press("Enter");
    await until(async () => (await decided()) !== was, "an answer");
    await page.waitForTimeout(100);
  }
  assert.ok(!(await decided()).includes("o"));

  // What is played of the first unit is what is written there, sample by sample.
  for (let i = 0; !/^Cuts 1 and 2/.test(await where()) && i < all; i++) {
    const was = await where();
    await page.keyboard.press("ArrowLeft");
    await until(async () => (await where()) !== was, "the one before");
  }
  const [last] = await played("2");
  await page.click("#tab-write");
  await page.click("#write");
  await page.waitForSelector("#written");
  const track = (name) => {
    const wav = readFileSync(join(folder, "Bread 19", "Bread 19 - tightened", `${name} - edited.wav`));
    const at = wav.indexOf("data") + 8;
    return Float64Array.from({ length: (wav.length - at) / 2 }, (_, i) => wav.readInt16LE(at + i * 2) / 32768);
  };
  const [ann, ben] = [track("Ann"), track("Ben")];
  const from = Math.max(0, Math.round(((await cuts())[0].cut.cut_out - 1.5) * RATE));
  let far = 0;
  for (let i = 100; i < last.length - 100; i++) far = Math.max(far, Math.abs(last[i] - ann[from + i] - ben[from + i]));
  assert.ok(far < 0.0002, `the sound is off by ${far}`);
  ok("what is played is what is written");
});
