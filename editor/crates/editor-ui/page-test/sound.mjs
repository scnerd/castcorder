// What the tracks show: waveforms, frequencies, or both.
//
// node sound.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const { page, ok, shot, ask, until, run } = await open("Bread 23", 30, {
  Ann: [["one", 2, 3], ["um", 4.2, 4.6], ["two", 5.5, 9], ["um", 12, 12.4], ["three", 13.2, 15]],
  Ben: [["yes", 18, 19]],
});
await run(async () => {
  const picture = (id) => page.evaluate((id) => document.getElementById(id).toDataURL(), id);
  // The tracks once nothing plays or loads any more.
  const still = async () => {
    for (let last = [], n = 0; n < 60; n++) {
      const now = [await picture("wave"), await picture("res")];
      if (now.every((p, i) => p === last[i])) return now;
      last = now;
      await page.waitForTimeout(500);
    }
    throw new Error("the tracks never came to rest");
  };
  const sound = () => page.locator("#sound").inputValue();
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  const seen = {};
  for (const mode of ["both", "spectrum", "wave", "both"]) {
    await until(async () => (await sound()) === mode, mode);
    const now = await still();
    if (seen[mode]) assert.ok(now.every((p, i) => p === seen[mode][i]), `${mode} the same again: ${now.map((p, i) => p === seen[mode][i])}`);
    for (const [other, was] of Object.entries(seen)) if (other !== mode) assert.ok(now[0] !== was[0], `${mode} is not ${other}`);
    seen[mode] = now;
    await shot(`sound-${mode}`);
    await page.keyboard.press("s");
  }
  ok("S goes through waveforms, frequencies and both, and back to the same picture");
  await until(async () => (await ask("state")).preferences.sound === "spectrum", "it to be remembered");
  await page.selectOption("#sound", "wave");
  await page.reload();
  await page.click("#tab-parts");
  assert.equal(await sound(), "wave");
  ok("what was chosen is there the next time");
});
