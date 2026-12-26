// Listening through the episode in the real page, and what is seen of it meanwhile.
//
// node listen.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const speak = (start, line) => line.split(" ").map((text, i) => [text, start + i * 0.5, start + i * 0.5 + 0.4]);
const { page, lit, ok, shot, project, until, ask, run } = await open("Bread 31", 90, {
  Ann: [
    ...speak(2, "Rye needs more water than wheat."),
    ...speak(9, "It also needs less time."),
    ...speak(20, "Salt goes in last because it slows the yeast down."),
    ...speak(40, "And then we wait."),
    ...speak(60, "The crust should sing when it comes out."),
  ],
  Ben: [...speak(13, "Less time than that?"), ...speak(30, "I always forget the salt.")],
});
await run(async () => {
  const word = (text) => page.locator("#words .word", { hasText: new RegExp(`^${text.replace(/[?.]/g, "\\$&")}$`) }).first();
  const again = () => page.textContent("#again");
  const plays = () => until(async () => (await again()).startsWith("Pause"), "it to play");
  const seconds = async () => {
    const [m, s] = (await page.textContent("#clock")).split(":");
    return m * 60 + +s;
  };
  const hears = (...words) => {
    const said = [];
    return until(async () => said.push(...(await lit())) && words.every((w) => said.includes(w)), words.join(" "), 12).then(() => said);
  };
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");

  await page.keyboard.press("Space");
  await plays();
  await hears("Rye", "needs");
  await word("last").click();
  await page.waitForTimeout(300);
  await plays();
  assert.ok((await seconds()) < 12, "a click leaves it where it plays");
  assert.ok(await page.locator("#caret").isVisible());
  await shot("listen-playing");
  await page.keyboard.press("Escape");
  await plays();
  ok("Space plays without choosing a start, and a click in the text does not stop it");

  await page.keyboard.press("Space");
  await until(async () => (await again()).startsWith("Play"), "it to stop");
  await page.keyboard.press("Space");
  await until(async () => (await seconds()) > 20.9, "it to go on from the cursor");
  await page.keyboard.press("Space");
  const stopped = await seconds();
  await page.waitForTimeout(200);
  await page.keyboard.press("Space");
  await plays();
  await page.waitForTimeout(200);
  assert.ok(Math.abs((await seconds()) - stopped) < 1.5, "it goes on from where it was");
  await page.keyboard.press("Space");
  ok("it plays from where the cursor was put, and else from where it stopped");

  // What is cut is not heard.
  await word("because").click();
  await word("yeast").click({ modifiers: ["Shift"] });
  await page.keyboard.press("Backspace");
  await until(async () => (await project()).parts.length === 1, "the cut");
  await plays();
  await until(async () => (await again()).startsWith("Play"), "the cut to be heard once", 12);
  await word("Salt").click();
  await lit();
  await page.keyboard.press("Space");
  const said = await hears("Salt", "last", "down.");
  for (const gone of ["because", "slows"]) assert.ok(!said.includes(gone), said.join(" "));
  await shot("listen-cut");
  ok("what is struck out is not heard");

  await page.keyboard.press("Space");
  await until(async () => !(await ask("listened")).every(([a, b]) => b < 20 || a > 22), "what was heard to be kept");
  const share = (text) => word(text).evaluate((node) => +node.closest("p").querySelector(".ear").dataset.much);
  assert.equal(await share("Salt"), 100);
  assert.equal(await share("crust"), 0);
  await word("crust").evaluate((node) => node.closest("p").querySelector(".ear").click());
  await until(async () => (await share("crust")) === 100, "it to be marked as heard");
  await page.reload();
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  await until(async () => (await share("crust")) === 100, "that to be known later");
  await word("crust").click({ button: "right" });
  await shot("listen-menu");
  await page.getByRole("menuitem", { name: "Mark as not heard" }).click();
  await until(async () => (await share("crust")) < 100, "a word to be marked as not heard");
  ok("what was heard is shown and kept, and can be marked");

  await word("wait.").click();
  await page.keyboard.press("m");
  await until(async () => (await project()).notes.length === 1, "the marker");
  await page.getByLabel("Note on the marker").fill("too long?");
  await page.keyboard.press("Enter");
  await until(async () => (await project()).notes[0]?.[1] === "too long?", "its note");
  assert.equal(await page.locator(".flag").count(), 1);
  await word("wait.").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Remove the marker" }).click();
  await until(async () => (await project()).notes.length === 0, "the marker to go");
  ok("a marker can be left anywhere, with a note");

  // Twice as fast, but not around the cut.
  await page.getByRole("button", { name: "2x", exact: true }).click();
  await word("Rye").click();
  await page.keyboard.press("Space");
  await until(async () => (await seconds()) > 2.5, "it to play");
  let [t, then] = [await seconds(), Date.now()];
  await page.waitForTimeout(3000);
  const pace = ((await seconds()) - t) / ((Date.now() - then) / 1000);
  assert.ok(pace > 1.8 && pace < 2.2, `${pace} times as fast`);
  await until(async () => (await seconds()) > 21, "the cut to come", 15);
  [t, then] = [await seconds(), Date.now()];
  await page.waitForTimeout(500);
  const slow = ((await seconds()) - t) / ((Date.now() - then) / 1000);
  assert.ok(slow > 0.6 && slow < 1.4, `${slow} times as fast before the cut`);
  await page.keyboard.press("Space");
  ok("it plays faster if asked to, and at normal speed around a cut");

  // The edge of the cut, on the tracks.
  const [part] = (await project()).parts;
  await word("slows").click();
  const box = await page.locator("#strip").boundingBox();
  const at = await page.evaluate(async () => (await import("/strip.js")).view());
  const x = (t) => box.x + ((t - at.from) / (at.to - at.from)) * box.width;
  await page.mouse.move(x(part.cut_in), box.y + 40);
  await page.mouse.down();
  await page.mouse.move(x(part.cut_in + 0.2), box.y + 40, { steps: 3 });
  await page.mouse.up();
  await until(async () => Math.abs((await project()).parts[0].cut_in - part.cut_in - 0.2) < 0.03, "the edge to move");
  await shot("listen-edge");
  await page.keyboard.press("Control+z");
  await until(async () => (await project()).parts[0].cut_in === part.cut_in, "the edge to go back");
  ok("the edges of a cut are dragged on the tracks");
});
