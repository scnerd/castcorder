// People who talk at the same time, in the real page.
//
// node lines.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const speak = (start, line, each = 0.4) => line.split(" ").map((text, i) => [text, start + i * each, start + i * each + each * 0.9]);
const { page, ok, shot, project, until, run } = await open("Bread 22", 90, {
  Ann: [
    ...speak(2, "I put the dough in the fridge over night because it gets so much more flavour that way and it is easier to shape in the morning."),
    ...speak(20, "What do you do with yours?"),
    ...speak(40, "The starter wants to be fed every day or it goes sour and then you have to begin again from the start which nobody likes."),
    ...speak(70, "Right, let us bake."),
    ...speak(80, "So then we"),
    ...speak(82, "leave it alone until the whole kitchen smells of bread and everyone comes down", 0.35),
  ],
  Ben: [
    ["Yeah.", 6.1, 6.5],
    ...speak(22.6, "Mine stays on the counter."),
    ...speak(44, "I never feed mine that often and it is still alive after ten years on a shelf."),
    ...speak(71.3, "Bake it is, and then we eat all of it."),
    ["Hmmmm.", 82.5, 86.5],
  ],
  Cat: [...speak(46, "Mine died twice."), ["Really?", 81.3, 81.8]],
});
await run(async () => {
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  await shot("lines");
  const lines = await page.evaluate(() =>
    [...document.querySelectorAll("#words p")].map((p) => {
      const lanes = [...p.querySelectorAll(".lanes")].length;
      return `${p.querySelector(".who").textContent} ${lanes ? "over" : "alone"} ${p.querySelectorAll(".word").length}`;
    }),
  );
  assert.deepEqual(lines, ["Ann over 28", "Ann alone 6", "Ben alone 5", "Ann over 45", "Ann alone 4", "Ben alone 10", "Ann over 19"]);
  const boxes = await page.evaluate(() =>
    [...document.querySelectorAll("#words p:last-of-type .lanes")].map((box) => [...box.children].map((n) => n.textContent).join(" ")),
  );
  assert.equal(boxes[0], "Cat Really?");
  assert.ok(boxes.length === 2 && boxes[1].startsWith("Ann ") && boxes[1].endsWith("Ben Hmmmm."), JSON.stringify(boxes));
  ok("only those who say something then have a line, and one's own words alone need none");
  ok("each turn is a paragraph, with those who talk during it");
  // Every word is at the same place across as what is said at that time.
  const words = await page.evaluate(() =>
    [...document.querySelectorAll("#words .lanes")].map((box) =>
      [...box.querySelectorAll(".word")].map((w) => {
        const r = w.getBoundingClientRect();
        return { i: +w.dataset.i, x: r.left, right: r.right, y: Math.round(r.top) };
      }),
    ),
  );
  for (const box of words) {
    const inTime = [...box].sort((a, b) => a.i - b.i);
    inTime.forEach((w, k) => assert.ok(!k || w.x >= inTime[k - 1].x - 1, JSON.stringify(inTime)));
    for (const a of box) for (const b of box) assert.ok(a.i === b.i || a.y !== b.y || a.right <= b.x + 1 || b.right <= a.x + 1, "words on each other");
  }
  assert.ok(words.some((box) => new Set(box.map((w) => w.y)).size === 3));
  ok("their lines go along with each other, and no word covers another one");

  // What is cut goes from everyone, so both are selected.
  const word = (text) => page.locator("#words .word", { hasText: new RegExp(`^${text}$`) });
  await word("often").click();
  await word("alive").click({ modifiers: ["Shift"] });
  const chosen = await page.evaluate(() => [...document.querySelectorAll(".word.sel")].map((w) => w.textContent));
  assert.ok(chosen.includes("often") && chosen.includes("alive") && chosen.includes("died") && chosen.length > 9, chosen.join(" "));
  await shot("lines-selected");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("ArrowUp");
  assert.ok((await page.locator(".word.sel").count()) < 4, "one word, and what is said over it");
  await word("often").click();
  await word("alive").click({ modifiers: ["Shift"] });
  await page.keyboard.press("Delete");
  await until(async () => (await project()).parts.length === 1, "the cut");
  await until(async () => (await page.locator(".word.gone").count()) === chosen.length, "all of them to go");
  await shot("lines-cut");
  ok("a stretch with several people is selected and cut as one");
});
