// What playback does by itself is said once (L13).
//
// node tips.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const speak = (start, line) => line.split(" ").map((text, i) => [text, start + i * 0.5, start + i * 0.5 + 0.4]);
const { page, ok, shot, ask, until, run } = await open("Bread 52", 30, {
  Ann: [...speak(1, "Rye needs more"), ["um", 2.8, 3.2], ...speak(3.5, "water than wheat."), ["um", 15, 15.4], ...speak(16, "And then we wait.")],
});
await run(async () => {
  const seen = async () => (await ask("state")).preferences.tips;
  const start = async () => {
    await page.reload();
    await page.click("#tab-parts");
    await page.waitForSelector("#words .word");
  };
  await ask("line", ["um", 0]);
  await start();
  await page.getByRole("button", { name: "2x", exact: true }).click();
  assert.equal(await page.locator("#tip").count(), 0);
  await page.keyboard.press("Space");
  await page.locator("#tip", { hasText: "New cuts play twice" }).waitFor();
  await shot("tip");
  const head = () => page.evaluate(async () => (await import("/parts.js")).head());
  const at = await head();
  await page.getByRole("button", { name: "Got it" }).click();
  await page.locator("#tip", { hasText: "Cuts play at 1x" }).waitFor();
  await until(async () => Math.abs((await head()) - at) > 0.3, "it to play on");
  await page.keyboard.press("Space");
  await page.locator("#again", { hasText: "Play" }).waitFor();
  ok("a tip comes when it first happens, one at a time, and the keys and the sound go on");

  // Stopped in the middle of the first of two, it starts over.
  await page.keyboard.press("Space");
  await until(async () => (await seen()).includes("over") || (await head()) > 6, "it to go on", 15);
  await page.keyboard.press("Space");
  const before = await seen();
  await ask("listen", [{ from: 0, to: 30, heard: false }]);
  await start();
  await page.keyboard.press("Space");
  await page.locator("#which[data-kind=before]").waitFor();
  assert.equal(await page.locator("#tip", { hasText: /twice|1x/ }).count(), 0, "not again");
  await page.keyboard.press("Space");
  assert.ok(before.includes("twice") && before.includes("slow"));
  ok("each is shown once");

  if (!(await page.locator("#tune").isVisible())) await page.click("#settings");
  if (!(await page.locator("#tips").isVisible())) await page.locator("#likes summary").click();
  await page.click("#tips");
  await until(async () => (await seen()).length === 0, "all to be forgotten");
  await ask("listen", [{ from: 0, to: 30, heard: false }]);
  await start();
  await page.keyboard.press("Space");
  await page.locator("#tip", { hasText: "New cuts play twice" }).waitFor();
  ok("the settings bring them back");
});
