// The tabs of the editor, gone through in no particular order: nothing is final until it is
// written, and not after that either.
//
// node tabs.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { existsSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { open } from "./app.mjs";

const speak = (start, line) =>
  line.split(" ").map((text, i) => [text, start + i * 0.4, start + i * 0.4 + 0.36]);
const um = (at) => ["um", at, at + 0.5];
const app = await open("Bread 15", 100, {
  Ann: [
    ...speak(2, "Is my microphone any better now?"),
    um(9),
    ...speak(15, "Hello and welcome to the bread show."),
    um(22),
    ...speak(25, "Today it is all about rye."),
    um(32),
    ...speak(36, "Rye takes its time."),
    ...speak(80, "Thanks for listening and see you next week."),
    ...speak(92, "Okay, that went well I think."),
  ],
  Ben: [...speak(6, "Much better, thank you."), ...speak(40, "It does, it really does.")],
});
const { page, ok, shot, project, until, folder } = app;
const tab = (name) => page.click(`#tab-${name}`);
const here = (name) => page.locator(`#tab-${name}[aria-current="true"]`).waitFor();
const count = (name) => page.locator(`#tab-${name} span`).textContent();
const choices = async () => (await project()).parts.map((p) => p.choice).join(" ");
const answers = async () => (await project()).cuts.filter((c) => c.decision !== "open").length;

await app.run(async () => {
  await here("parts");
  await page.waitForSelector(".word.maybe");
  const all = (await project()).cuts.length;
  assert.equal(await count("parts"), "2 to go");
  assert.equal(await count("cuts"), `${all} to go`);

  // Straight to the end, back to the cuts, and only then the longer parts.
  await tab("write");
  await page.getByText(`${all} not answered`).waitFor();
  await page.getByText("never changed").waitFor();
  await page.fill("#to", join(folder, "elsewhere"));
  await shot("tab-write");
  await tab("cuts");
  await page.waitForSelector("#wave");
  await shot("tab-cuts");
  await page.keyboard.press("Enter");
  await until(async () => (await answers()) === 1, "a cut to be accepted with the key right after the tab was clicked");
  await until(async () => (await count("cuts")) === `${all - 1} to go`, "the count");
  await tab("parts");
  assert.equal(await choices(), "open open");
  ok("the tabs open in any order, and say what is still to go");

  const inside = (await project()).cuts.filter((c) => c.cut.cut_out < 14).length;
  assert.ok(inside > 0, "there are cuts in the chatter");
  await page.click("#acc");
  await until(async () => (await project()).cuts.length === all - inside, "the cuts in it to go");
  await shot("tab-parts");
  await until(async () => /^Part 2/.test(await page.textContent("#where")), "the next part");
  await page.keyboard.press("ArrowLeft");
  await until(async () => /^Part 1/.test(await page.textContent("#where")), "the first part to be back");
  await page.click("#rej");
  await until(async () => (await project()).cuts.length === all, "the cuts in it to come back");
  assert.equal(await answers(), 1, "with their answers");
  ok("a part that is kept after all brings the cuts in it back");

  // Undo goes to where the change was made.
  await tab("write");
  await page.click("#undo");
  await here("parts");
  await until(async () => (await choices()) === "cut open", "the part to be cut again");
  await tab("cuts");
  await page.keyboard.press("z");
  await here("parts");
  await until(async () => (await choices()) === "open open", "the part to be open again");
  await page.keyboard.press("z");
  await here("cuts");
  await until(async () => (await answers()) === 0, "the cut to be open again");
  assert.match(await page.textContent("#where"), /^Cut 1 of/);
  assert.ok(await page.locator("#undo").isDisabled());
  ok("undo works on every tab, and goes to what it took back");

  // The whole episode leads to both kinds.
  const over = await page.locator("#over").boundingBox();
  const click = (t, y) => page.mouse.click(over.x + (t / 100) * over.width, over.y + y);
  await click(94, 10);
  await here("parts");
  await until(async () => /^Part 2 of 2: After the show/.test(await page.textContent("#where")), "the part that was clicked");
  await click(32.2, over.height - 6);
  await here("cuts");
  const at = (await project()).cuts.findIndex((c) => c.kind === "um" && c.cut.cut_out > 26);
  assert.match(await page.textContent("#where"), new RegExp(`^Cut ${at + 1} of`));
  ok("a click on the whole episode goes to a longer part or a cut");

  // Sound belongs to the tab it was started on.
  await tab("parts");
  await page.click("#before");
  await page.locator(".word.now").first().waitFor();
  await tab("cuts");
  await tab("parts");
  assert.match(await page.textContent("#again"), /^Play/);
  await page.waitForSelector(".word.maybe");
  assert.equal(await page.locator(".word.now").count(), 0);
  ok("leaving a tab stops what it was playing");

  // The settings stay beside all of them.
  await page.getByLabel("Look for chatter around the show").uncheck();
  await page.getByText("Nothing was found that sounds like").waitFor();
  assert.equal(await count("parts"), "none");
  await page.getByRole("button", { name: "Show an um" }).click();
  await here("cuts");
  await tab("parts");
  await page.keyboard.press("z");
  await page.locator(".word.maybe").first().waitFor();
  ok("a setting shows what it does on the tab that is open");

  const before = readdirSync(folder).sort();
  assert.ok(!before.includes("elsewhere"), "nothing is written before it is asked for");
  await tab("write");
  assert.equal(await page.inputValue("#to"), join(folder, "elsewhere"));
  await page.click("#write");
  await page.waitForSelector("#written");
  assert.ok(existsSync(join(folder, "elsewhere", "Ann - edited.wav")));
  await tab("cuts");
  await page.keyboard.press("Enter");
  await until(async () => (await answers()) === 1, "an answer after writing");
  await tab("write");
  await page.waitForSelector("#write");
  assert.notEqual(await page.inputValue("#to"), join(folder, "elsewhere"));
  ok("it is written once asked for, and editing goes on after that");
});
