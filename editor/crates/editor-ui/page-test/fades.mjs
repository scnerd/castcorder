// The fade before a cut and the one after it, each as long as the person makes it (T9).
//
// node fades.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const speak = (start, line) => line.split(" ").map((text, i) => [text, start + i * 0.5, start + i * 0.5 + 0.4]);
const { page, ok, shot, ask, project, until, run } = await open("Bread 51", 40, {
  Ann: [...speak(1, "Rye needs more"), ["um", 4, 4.4], ...speak(6, "water than wheat."), ...speak(20, "And then we wait.")],
  Ben: [...speak(10, "Less time than that?")],
});
const near = (a, b, most = 0.05) => Math.abs(a - b) < most;

await run(async () => {
  await page.waitForSelector("#wave");
  const um = async () => (await project()).cuts.find((c) => c.kind === "um");
  const { cut } = await um();
  assert.deepEqual(cut.longer, [0, 0]);
  assert.equal(await page.inputValue("#nfadeout"), cut.fade.toFixed(2));
  assert.equal(await page.inputValue("#nfadein"), cut.fade.toFixed(2));

  await page.click("#settings");
  // By number.
  await page.fill("#nfadeout", "0.1");
  await page.locator("#nfadeout").blur();
  await until(async () => near((await um()).cut.fade, 0.1, 0.001), "the shorter fade");
  const made = (await um()).cut;
  assert.ok(made.longer[0] === 0 && near(made.longer[1], cut.fade - 0.1, 0.001), JSON.stringify(made));
  assert.deepEqual([made.cut_out, made.cut_in], [cut.cut_out, cut.cut_in]);
  await shot("fades-cuts");
  ok("each fade has its own number on the Cuts tab");

  await page.click("#reset");
  await until(async () => (await um()).cut.longer[1] === 0 && near((await um()).cut.fade, cut.fade, 0.001), "the fades as they were");
  ok("and is put back with the rest");

  // On the tracks of the transcript: the square after the cut is dragged, and only that fade grows.
  await ask("answer", [{ id: (await um()).id, decision: "accepted" }]);
  await page.reload();
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  const place = async (t) => {
    const box = await page.locator("#strip").boundingBox();
    const { from, to } = await page.evaluate(async () => (await import("/strip.js")).view());
    return box.x + ((t - from) / (to - from)) * box.width;
  };
  const top = (await page.locator("#strip").boundingBox()).y + 28;
  const drag = async (from, to) => {
    await page.mouse.move(await place(from), top);
    await page.mouse.down();
    await page.mouse.move(await place(to), top, { steps: 5 });
    await page.mouse.up();
  };
  await drag(cut.cut_in + cut.fade / 2, cut.cut_in + 0.6);
  await until(async () => (await um()).cut.longer[1] > 0.1, "the fade-in to be longer");
  const longer = (await um()).cut;
  assert.ok(near(longer.fade, cut.fade) && longer.longer[0] === 0, JSON.stringify(longer));
  assert.ok(near(longer.fade / 2 + longer.longer[1], 0.6), JSON.stringify(longer));
  assert.deepEqual([longer.cut_out, longer.cut_in], [cut.cut_out, cut.cut_in]);
  await shot("fades-transcript");
  ok("the square after a cut makes its fade-in longer, and nothing else");

  await drag(cut.cut_out - cut.fade / 2, cut.cut_out - 0.05);
  await until(async () => near((await um()).cut.fade, 0.1), "a shorter fade-out");
  const short = (await um()).cut;
  assert.ok(near(short.fade + short.longer[1], longer.fade + longer.longer[1]), JSON.stringify(short));
  ok("the square before it makes the fade-out shorter, and the fade-in stays");
  await page.keyboard.press("Control+z");
  await until(async () => near((await um()).cut.fade, cut.fade), "undo");

  // Words that were cut have the same squares.
  await page.locator("#words .word", { hasText: /^than$/ }).last().dblclick();
  await page.keyboard.press("Delete");
  await until(async () => (await project()).parts.length === 1, "the word to be cut");
  const [part] = (await project()).parts;
  const out = part.cut_out - part.fade / 2;
  const zoom = await place(out);
  await page.mouse.move(Math.min(zoom, (await place(part.cut_out)) - 9), top);
  await page.mouse.down();
  await page.mouse.move(await place(part.cut_out - 0.4), top, { steps: 5 });
  await page.mouse.up();
  await until(async () => (await project()).parts[0].longer[0] > 0.1, "its fade-out to be longer");
  const now = (await project()).parts[0];
  assert.ok(near(now.cut_out, part.cut_out, 0.001) && now.longer[1] === 0, JSON.stringify(now));
  ok("a cut that was made in the transcript has both too");
});
