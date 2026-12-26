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
  const marked = (mark) => page.evaluate((mark) => [...document.querySelectorAll(`.word.${mark}`)].map((w) => w.textContent).join(" "), mark);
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
  await until(async () => (await page.locator("#when").textContent()) !== "", "the last marker");
  await page.keyboard.press("e");
  await page.keyboard.type("too long?");
  await page.keyboard.press("Enter");
  await until(async () => (await project()).notes[0]?.[1] === "too long?", "its note");
  assert.equal(await page.locator(".flag").count(), 1);
  await word("wait.").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Remove the marker" }).click();
  await until(async () => (await project()).notes.length === 0, "the marker to go");
  ok("a marker can be left anywhere, with a note");

  // One right where the tracks are clicked, between words, on that person's track.
  await word("wait.").click();
  const lanes = await page.locator("#strip").boundingBox();
  const along = (t) =>
    page.evaluate(async (t) => {
      const { from, to } = (await import("/strip.js")).view();
      return (t - from) / (to - from);
    }, t);
  const near = async (t) => lanes.x + (await along(t)) * lanes.width;
  const low = lanes.y + lanes.height * 0.8;
  await page.mouse.click(await near(43.2), low);
  await page.keyboard.press("m");
  await until(async () => (await project()).notes.length === 1, "the marker between words");
  const [[spot, , who]] = (await project()).notes;
  assert.ok(Math.abs(spot - 43.2) < 0.05, `at ${spot}`);
  assert.equal(who, "Ben");
  await shot("listen-marker");
  await page.mouse.move((await near(spot)) + 4, lanes.y + 5);
  await page.mouse.down();
  await page.mouse.move(await near(44.5), lanes.y + 5, { steps: 4 });
  await page.mouse.up();
  await until(async () => Math.abs((await project()).notes[0][0] - 44.5) < 0.1, "it to be dragged");
  assert.equal((await project()).notes[0][2], "Ben");
  await page.mouse.click((await near(44.5)) + 4, low, { button: "right" });
  await page.getByRole("menuitem", { name: "Remove the marker" }).click();
  await until(async () => (await project()).notes.length === 0, "it to go");
  ok("a marker goes where the tracks are clicked, on that track, and can be dragged");

  // One while it plays, with what was written for it before, and a note on it after another one.
  const notes = async () => (await project()).notes;
  await page.getByLabel("Next marker").fill("first");
  await page.keyboard.press("Enter");
  await word("Salt").click();
  await page.keyboard.press("Space");
  await page.waitForTimeout(400);
  await page.keyboard.press("m");
  await until(async () => (await notes())[0]?.[1] === "first", "a marker with that note");
  await until(async () => (await page.getByLabel("Next marker").inputValue()) === "", "it to be used up");
  await until(async () => (await page.locator("#note").inputValue()) === "first", "its note to be there");
  await page.keyboard.press("e");
  await page.keyboard.press("End");
  await page.keyboard.type(", and more");
  const [[first]] = await notes();
  await ask("flag", { at: first + 1.5, text: "second" });
  await until(async () => (await seconds()) > first + 2, "it to play past another one");
  assert.equal(await page.locator("#note").inputValue(), "first, and more");
  await page.keyboard.press("Enter");
  await until(async () => (await notes())[0][1] === "first, and more", "the note on the one that was meant");
  assert.equal((await notes())[1][1], "second");
  await until(async () => (await page.locator("#note").inputValue()) === "second", "the one that came last");
  await shot("listen-notes");
  await page.keyboard.press("Space");
  for (const [at] of await notes()) await ask("flag", { at, text: null });
  await page.reload();
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  ok("the last marker can be written on while it plays, and the next one ahead");

  // Twice as fast, but not around the cut.
  await page.getByRole("button", { name: "2x", exact: true }).click();
  await word("Rye").click();
  await page.keyboard.press("Space");
  await until(async () => (await seconds()) < 2.4, "it to begin");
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

  await page.fill("#speed", "3.2");
  await page.keyboard.press("Enter");
  await word("And").click();
  await page.keyboard.press("Space");
  await until(async () => (await seconds()) < 41, "it to begin");
  await until(async () => (await seconds()) > 41, "it to play");
  [t, then] = [await seconds(), Date.now()];
  await page.waitForTimeout(2000);
  const quick = ((await seconds()) - t) / ((Date.now() - then) / 1000);
  assert.ok(quick > 2.8 && quick < 3.6, `${quick} times as fast`);
  await page.keyboard.press("Space");
  await page.getByRole("button", { name: "1x", exact: true }).click();
  ok("any other speed can be typed");

  // Where the first unheard moment is, and then the next one.
  await ask("listen", [{ from: 0, to: 9, heard: true }, { from: 9, to: 12, heard: false }, { from: 12, to: 60, heard: true }, { from: 60, to: 90, heard: false }]);
  await page.reload();
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  await until(async () => Math.abs((await seconds()) - 9) < 0.2, "it to be where it was left off");
  await word("Salt").click();
  await page.keyboard.press("j");
  await until(async () => Math.abs((await seconds()) - 9.5) < 0.6, "the first unheard moment");
  await page.keyboard.press("j");
  await until(async () => (await seconds()) >= 59.9 && (await seconds()) < 65, "the next one");
  await page.keyboard.press("Space");
  ok("a key leads to what was not heard yet");

  // The tracks hold still while it plays, and turn at the edge.
  const view = () => page.evaluate(async () => {
    const { from, to } = (await import("/strip.js")).view();
    return [from, to];
  });
  const shaded = () => marked("seen");
  await word("Rye").click();
  await page.keyboard.press("Space");
  await page.waitForTimeout(300);
  const [from, to] = await view();
  await until(async () => (await seconds()) > to - 2, "it to get near the edge", 15);
  assert.deepEqual(await view(), [from, to], "they hold still");
  assert.match(await shaded(), /^Rye needs .* It /);
  await until(async () => (await view())[0] > from + 5, "the next page");
  await shot("listen-page");
  // Away from it, and back.
  const strip = await page.locator("#strip").boundingBox();
  await page.mouse.move(strip.x + 800, strip.y + 50);
  await page.mouse.down({ button: "middle" });
  await page.mouse.move(strip.x + 20, strip.y + 50, { steps: 5 });
  await page.mouse.up({ button: "middle" });
  await page.locator("#back").waitFor();
  const [there] = await view();
  await page.waitForTimeout(500);
  assert.equal((await view())[0], there, "they stay where they were put");
  await page.keyboard.press("f");
  await page.locator("#back").waitFor({ state: "hidden" });
  await page.keyboard.press("Space");
  ok("the tracks hold still, turn at the edge, and can be moved away and back");

  // Selected on the tracks, as in the text.
  await word("Salt").click();
  const [a, b] = await view();
  const on = (t) => strip.x + ((t - a) / (b - a)) * strip.width;
  await page.mouse.move(on(20.45), strip.y + 90);
  await page.mouse.down();
  await page.mouse.move(on(21.45), strip.y + 90, { steps: 4 });
  await page.mouse.up();
  assert.equal(await marked("sel"), "goes in");
  await page.mouse.move(on(20.2), strip.y + 50);
  await until(async () => (await marked("lit")) === "Salt", "the word under the mouse");
  await page.mouse.click(on(20.6), strip.y + 50);
  assert.equal(await marked("sel"), "");
  assert.ok(Math.abs((await seconds()) - 20.6) < 0.15, "a click goes there");
  await shot("listen-tracks");
  ok("words are selected on the tracks, and what is pointed at lights up");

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
