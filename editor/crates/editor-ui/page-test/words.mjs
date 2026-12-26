// The transcript in the real page, edited like a document.
//
// node words.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const speak = (start, line) => line.split(" ").map((text, i) => [text, start + i * 0.5, start + i * 0.5 + 0.4]);
const { page, lit, ok, shot, project, until, run } = await open("Bread 21", 60, {
  Ann: [
    ...speak(2, "Rye needs more water than wheat."),
    ["um", 8, 8.4],
    ...speak(9, "It also needs less time."),
    ...speak(20, "Salt goes in last because it slows the yeast down."),
    ...speak(40, "And then we wait."),
  ],
  Ben: [...speak(13, "Less time than that?"), ...speak(30, "I always forget the salt.")],
});
await run(async () => {
  const word = (text) => page.locator("#words .word", { hasText: new RegExp(`^${text.replace(/[?.]/g, "\\$&")}$`) }).first();
  const marked = (mark) => page.evaluate((mark) => [...document.querySelectorAll(`.word.${mark}`)].map((w) => w.textContent).join(" "), mark);
  const becomes = (mark, text) => until(async () => (await marked(mark)) === text, `${mark}: ${text}`, 4);
  const said = async () => (await project()).parts.map((p) => p.choice);
  const drag = async (from, to) => {
    const [a, b] = [await word(from).boundingBox(), await word(to).boundingBox()];
    await page.mouse.move(a.x + 4, a.y + 8);
    await page.mouse.down();
    await page.mouse.move(b.x + b.width - 4, b.y + 8, { steps: 6 });
    await page.mouse.up();
  };
  await page.click("#tab-parts");
  await page.getByText("No longer parts").waitFor();
  await page.waitForSelector("#words .word");
  assert.equal(await page.locator("#words .word").count(), 35);
  assert.ok(await page.locator("#acc").isDisabled());
  ok("all that is said is there, also when nothing was found");

  await drag("because", "down.");
  await becomes("sel", "because it slows the yeast down.");
  await shot("words-drag");
  await page.keyboard.press("Delete");
  await becomes("gone", "because it slows the yeast down.");
  await becomes("sel", "");
  await until(async () => (await page.textContent("#where")).startsWith("Part 1 of 1: Picked by you"), "it to be on screen");
  await page.locator("#after[aria-pressed=true]").waitFor();
  await shot("words-cut");
  const [part] = (await project()).parts;
  assert.ok(part.cut_out > 21.6 && part.cut_out < 22.1 && part.cut_in > 24.9 && part.cut_in < 30, JSON.stringify(part));
  ok("words that are selected with the mouse are cut with Delete, struck out, and heard without");

  await page.keyboard.press("Control+z");
  await becomes("gone", "");
  assert.deepEqual(await said(), []);
  ok("it can be undone");

  // With the keys: three words, and then the cursor alone, up and down again.
  const before = (text) => word(text).click({ position: { x: 7, y: 8 } });
  const cursor = () => page.locator("#caret").boundingBox();
  await before("goes");
  await becomes("sel", "");
  const there = await cursor();
  assert.ok(Math.abs(there.x - (await word("goes").boundingBox()).x) < 4, "the cursor is where the click was");
  for (let i = 0; i < 3; i++) await page.keyboard.press("Shift+ArrowRight");
  await becomes("sel", "goes in last");
  await page.keyboard.press("ArrowRight");
  await becomes("sel", "");
  await page.keyboard.press("ArrowDown");
  assert.ok((await cursor()).y > there.y + 10, "the cursor moves down");
  await page.keyboard.press("Home");
  await page.keyboard.press("Shift+End");
  await becomes("sel", "I always forget the salt.");
  await word("yeast").dblclick();
  await becomes("sel", "yeast");
  await word("goes").click();
  await word("last").click({ modifiers: ["Shift"] });
  await lit();
  await page.keyboard.press("Space");
  await until(async () => (await page.textContent("#again")).startsWith("Pause"), "it to play");
  await until(async () => (await page.textContent("#again")).startsWith("Play these"), "it to end", 6);
  const heard = await lit();
  assert.ok(heard.includes("goes") && heard.includes("last") && !heard.includes("slows"), heard.join(" "));
  ok("words are selected with the keys as well, and played by themselves");

  await page.keyboard.press("Backspace");
  await becomes("gone", "goes in last");
  // What goes right beside it is one cut with it, also in the middle of a sentence.
  await before("because");
  await page.keyboard.press("Delete");
  await becomes("gone", "goes in last because");
  assert.deepEqual(await said(), ["cut"]);
  // The cursor is past it, so that the next key takes the next word, in either direction.
  await page.keyboard.press("Delete");
  await becomes("gone", "goes in last because it");
  await page.keyboard.press("Control+z");
  await becomes("gone", "goes in last because");
  await before("goes");
  await page.keyboard.press("Backspace");
  await becomes("gone", "Salt goes in last because");
  await page.keyboard.press("Control+z");
  await becomes("gone", "goes in last because");
  await word("last").click({ button: "right" });
  await shot("words-menu");
  await page.getByRole("menuitem", { name: "Put back" }).click();
  await becomes("gone", "goes in because");
  assert.deepEqual(await said(), ["cut", "cut"]);
  await shot("words-split");
  await word("goes").click();
  await word("because").click({ modifiers: ["Shift"] });
  await page.keyboard.press("r");
  await becomes("gone", "");
  assert.deepEqual(await said(), []);
  ok("words beside a cut join it, and any of them can be put back");

  // An um that was accepted is struck out here too.
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  const um = (await project()).cuts.findIndex((c) => c.kind === "um");
  while (!/um/.test(await page.textContent("#where"))) await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  await until(async () => (await project()).cuts[um].decision === "accepted", "the um to go");
  await page.click("#tab-parts");
  await becomes("small", "um");
  await word("um").click();
  await page.keyboard.press("r");
  await becomes("small", "");
  assert.equal((await project()).cuts[um].decision, "rejected");
  ok("an um that goes is struck out, and can be put back");
});
