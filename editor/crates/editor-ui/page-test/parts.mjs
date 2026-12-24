// The longer parts in the real page: chatter around the show, a retake and an outtake.
//
// node parts.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { open } from "./app.mjs";

const LONG = 100;
const speak = (start, line) =>
  line.split(" ").map((text, i) => [text, start + i * 0.4, start + i * 0.4 + 0.36]);
const app = await open("Bread 13", LONG, {
  Ann: [
    ...speak(2, "Is my microphone any better now?"),
    ...speak(15, "Hello and welcome to the bread show."),
    ...speak(25, "The thing about sourdough is that it never"),
    ...speak(32, "The thing about sourdough is that it takes time."),
    ...speak(80, "Thanks for listening and see you next week."),
    ...speak(92, "Okay, that went well I think."),
  ],
  Ben: [...speak(6, "Much better, thank you."), ...speak(40, "It does, it really does.")],
});
const { page, ok, shot, project, until, folder } = app;
await app.run(async () => {
  await page.waitForSelector("#parts .part");
  const titles = await page.locator("#parts .open b").allTextContents();
  assert.deepEqual(
    titles.map((t) => t.split(",")[0]),
    ["Before the show", "Said again right after", "After the show"],
  );
  ok("the longer parts are shown first");
  await page.waitForSelector(".word.gone");
  await shot("parts");
  assert.equal(await page.locator(".word.gone").count(), 10);

  // The question belongs in the show after all: the part ends before Ben answers.
  await page.getByRole("button", { name: "now?", exact: true }).click();
  await page.getByRole("button", { name: "Cut ends here" }).click();
  await until(async () => (await project()).parts[0].said[1] < 5, "the edge to move");
  await page.getByRole("button", { name: "Much", exact: true }).waitFor();
  assert.equal(await page.locator(".word.gone").count(), 6);
  await page.getByRole("button", { name: "thank", exact: true }).click();
  await page.getByRole("button", { name: "Cut ends here" }).click();
  await until(async () => (await project()).parts[0].said[1] > 5, "the edge to move back");
  ok("an edge moves to the word that was picked");

  await page.getByRole("button", { name: "Play the join" }).click();
  await page.getByRole("button", { name: "Stop" }).click();
  const choose = (n, name) =>
    page.locator(".part").nth(n).getByRole("button", { name, exact: true }).click();
  const choices = async () => (await project()).parts.map((p) => p.choice).join(" ");
  await choose(0, "Cut");
  await until(async () => (await choices()) === "cut open open", "the first cut");
  await choose(1, "Cut, save as outtake");
  await until(async () => (await choices()) === "cut outtake open", "the outtake");
  await choose(2, "Keep");
  await until(async () => (await choices()) === "cut outtake keep", "the last to stay");
  ok("each part can go, stay, or be saved as an outtake");
  const { cuts, parts } = await project();
  assert.ok(cuts.every((c) => parts.slice(0, 2).every((p) => c.cut.cut_in < p.cut_out || c.cut.cut_out > p.cut_in)));
  ok("small cuts inside a part that goes are not asked about");

  await page.click("#cuts");
  await page.waitForSelector("#wave");
  await shot("after-parts");
  await page.getByRole("button", { name: "Finish" }).click();
  await page.click("#write");
  await page.waitForSelector("#written");
  await shot("parts-written");
  const out = join(folder, "Bread 13", "Bread 13 - tightened");
  const seconds = (path) => {
    const wav = readFileSync(join(out, path));
    const at = wav.indexOf("data") + 8;
    return (wav.length - at) / wav.readUInt32LE(28);
  };
  const gone = parts.slice(0, 2).map((p) => p.cut_in - p.cut_out);
  assert.ok(Math.abs(seconds("Ann - edited.wav") - (LONG - gone[0] - gone[1])) < 0.01);
  assert.ok(Math.abs(seconds("Outtakes/Ann.wav") - gone[1]) < 0.01);
  assert.ok(existsSync(join(out, "Outtakes", "Ben.wav")));
  ok("the edit leaves them out, and the outtake is written by itself");
});
