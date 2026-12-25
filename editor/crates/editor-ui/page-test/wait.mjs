// What the page shows while the app does something that takes a while, with an episode that is long
// enough to see it. Run: node wait.mjs [SHOTS]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const LONG = 600;
const said = (from) =>
  Array.from({ length: 24 }, (_, i) => [i % 3 ? "well" : "um", from + i * 24, from + i * 24 + 2]);
const app = await open("Bread 14", LONG, { Ann: said(3), Ben: said(9), Cat: said(15) }, false);
const { page, ok, shot, ask, project, recordings, run } = app;

// Notes every value the bar has from now on.
const watch = () =>
  page.evaluate(() => {
    self.bars = [];
    const look = () => {
      const bar = document.querySelector("progress");
      if (bar) self.bars.push([bar.position, document.getElementById("doing").textContent]);
      requestAnimationFrame(look);
    };
    look();
  });
const seen = async () => {
  const bars = await page.evaluate(() => self.bars.filter(([done]) => done >= 0));
  assert.ok(new Set(bars.map(([done]) => done)).size > 2, `the bar moves: ${JSON.stringify(bars.at(-1))}`);
  assert.ok(bars.every(([done], i) => i === 0 || done >= bars[i - 1][0]), "the bar never goes back");
  return new Set(bars.map(([, doing]) => doing));
};

await run(async () => {
  await ask("open", [recordings]);
  await page.reload();
  await page.waitForSelector("#name");
  await page.getByRole("button", { name: "Find cuts" }).click();
  await page.waitForSelector("progress");
  await page.getByRole("button", { name: "Stop" }).click();
  await page.waitForSelector("#name");
  assert.equal((await ask("job")).running, false);
  ok("listening can be stopped, and the settings are there again");

  await watch();
  await page.getByRole("button", { name: "Find cuts" }).click();
  await page.waitForSelector("progress[value]");
  await shot("listening");
  await page.waitForSelector("#wave", { timeout: 60000 });
  const heard = await seen();
  for (const name of ["Ann", "Ben", "Cat"]) assert.ok(heard.has(`Measuring the sound: ${name}`));
  ok("one bar goes from start to end while it listens, and names the track at hand");

  await page.getByRole("button", { name: "Finish" }).click();
  await page.fill("#to", recordings);
  await page.click("#write");
  await page.waitForSelector("#say:not([hidden])");
  assert.match(await page.textContent("#say"), /already exists/);
  assert.equal(await page.locator("dialog").count(), 0);
  await page.fill("#to", (await project()).suggested);
  ok("what cannot be written is explained, and the page is there again");

  await watch();
  await page.click("#write");
  await page.waitForSelector("dialog progress[value]");
  await shot("writing");
  // Nothing behind the bar can be changed until it is done.
  const before = JSON.stringify((await project()).cuts);
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  assert.equal(await page.locator("dialog[open]").count(), 1);
  await page.waitForSelector("#written", { timeout: 60000 });
  assert.equal(await page.locator("dialog").count(), 0);
  assert.equal(JSON.stringify((await project()).cuts), before);
  assert.ok((await seen()).has("Writing the edited tracks: Cat"));
  ok("a bar shows how far writing is, over a page that waits for it");
});
