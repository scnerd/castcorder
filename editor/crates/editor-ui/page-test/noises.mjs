// Sounds that someone makes while they say nothing go from their own track only (N1-N4).
//
// node noises.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const { page, ok, shot, ask, project, until, run } = await open("Bread 61", 50, {
  Ann: [["one", 1, 4], ["um", 4.6, 5], ["two", 5.6, 9], ["~", 14, 14.6], ["(laugh)", 19, 20.5], ["three", 26, 30], ["~", 37, 37.4], ["four", 44, 48]],
  Ben: [["five", 10, 25], ["six", 30.5, 43]],
});
const noises = async () => (await project()).cuts.filter((c) => c.kind === "noise");
const box = (id) => page.locator(`#${id}`);

await run(async () => {
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  const found = await noises();
  assert.deepEqual(found.map((c) => [c.who, Math.round(c.gap[0]), c.quiet, c.decision]), [["Ann", 14, true, "open"], ["Ann", 37, true, "open"]]);
  assert.ok(found[0].cut.cut_out < 13 && found[0].cut.cut_in > 15.6, "the quiet around it goes too");
  ok("a rustle under someone else's words is suggested, and a laugh is not");

  assert.match(await page.textContent("#where"), /^Cut 1 of 1: Ann, um/);
  assert.match(await page.textContent("#tab-sounds"), /Sounds\s+2 to go/);
  await page.click("#tab-sounds");
  await until(async () => /^Sound 1 of 2: Ann. Keep it\?$/.test(await page.textContent("#where")), "the first sound");
  assert.match(await box("said").textContent(), /Would you keep this sound/);
  for (const id of ["l2", "way", "several"]) assert.equal(await box(id).isVisible(), false, id);
  assert.deepEqual(await page.locator("#l1 .heads span").allTextContents(), ["Ann"]);
  assert.equal(await box("others").getAttribute("aria-pressed"), "false");
  await new Promise((done) => setTimeout(done, 400));
  await shot("sounds");
  for (const [width, height] of [[1000, 680], [1400, 875], [1280, 860]]) {
    await page.setViewportSize({ width, height });
    const tops = await page.locator("#bar button").evaluateAll((all) => all.map((b) => Math.round(b.getBoundingClientRect().top)));
    assert.equal(tops.length, 7);
    assert.equal(new Set(tops).size, 1, `the buttons on one row at ${width} x ${height}: ${tops}`);
  }
  await page.keyboard.press("o");
  assert.equal(await box("others").getAttribute("aria-pressed"), "true");
  assert.equal(await box("l2").isVisible(), true);
  assert.deepEqual(await page.locator("#l1 .heads span").allTextContents(), ["Ann", "Ben"]);
  await new Promise((done) => setTimeout(done, 400));
  await shot("sounds-others");
  await page.keyboard.press("o");
  assert.equal(await box("l2").isVisible(), false);
  ok("each sound is asked about by itself, with the others only if they are switched on");

  const score = found[1].score;
  assert.match(await page.textContent("#score"), /^Score \d+\./);
  await page.keyboard.press("Enter");
  await until(async () => (await noises())[0].decision === "accepted", "the answer");
  assert.ok((await noises())[1].score > score, "one answer says something about the next");
  await until(async () => /^Sound 2 of 2/.test(await page.textContent("#where")), "the next one");
  assert.match(await page.locator('.plot[data-kind="noise"]').textContent(), /Sounds: none auto-removed/);
  assert.match(await page.textContent("#tally"), /1 removed, 0 kept, 1 to go/);
  await page.keyboard.press("r");
  await page.locator("#done", { hasText: "All sounds answered" }).waitFor();
  await page.keyboard.press("z");
  await until(async () => /^Sound 2 of 2/.test(await page.textContent("#where")), "back to it");
  await page.click("#tab-cuts");
  assert.match(await page.textContent("#where"), /^Cut 1 of 1/);
  await page.click("#tab-write");
  await page.locator("#write-up", { hasText: "1 of 2 sounds removed, 0 more automatically, 0 kept" }).waitFor();
  ok("answers are learned from, and nothing goes by itself");

  const ticked = page.locator('input[name="noises"]');
  if (!(await ticked.isVisible())) await page.click("#settings");
  await ticked.uncheck();
  await until(async () => (await noises()).length === 1, "only the answered one");
  await ticked.check();
  await until(async () => (await noises()).length === 2, "both");
  ok("the setting turns them off, and answers stay");

  // The page and the app must agree on what a silence and a cut come to (N4).
  const [one, two] = await page.evaluate(async () => {
    const { steps, stretches } = await import("/removal.js");
    const cut = { cut_out: 10, cut_in: 14, fade: 1 };
    const quiet = { cut_out: 12, cut_in: 20, fade: 1, quiet: ["Ann"] };
    return ["Ann", "Ben"].map((name) => stretches(steps([cut, quiet], name), 0, 30));
  });
  assert.deepEqual(one.map((s) => [s.from, s.to, s.shift]), [[0, 10.5, 0], [19.5, 30, -4]]);
  assert.deepEqual(two.map((s) => [s.from, s.to, s.shift]), [[0, 10.5, 0], [13.5, 30, -4]]);
  ok("a silence and a cut that meet become one");
});
