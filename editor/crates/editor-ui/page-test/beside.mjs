// Words that are cut right beside others, and cuts that were lost before that was right.
//
// node beside.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { open } from "./app.mjs";

const row = (start, line, gap = 0.12) => line.split(" ").map((text, i) => [text, start + i * (0.4 + gap), start + i * (0.4 + gap) + 0.4]);
const { page, ok, shot, ask, project, until, folder, run } = await open("Bread 50", 40, {
  Ann: [...row(2, "one um two um three four um um five six"), ...row(20, "seven um eight nine ten")],
  Ben: [...row(10, "yes um right"), ["um", 22.6, 23]],
});
await run(async () => {
  const word = (text) => page.locator("#words .word", { hasText: new RegExp(`^${text}$`) }).first();
  // Everything that is taken out, from what the app says.
  const goes = async () => {
    const { cuts, parts } = await project();
    const small = cuts.filter((c) => c.auto || c.decision === "accepted").map((c) => [c.cut.cut_out, c.cut.cut_in]);
    return [...small, ...parts.filter((p) => p.choice === "cut" || p.choice === "outtake").map((p) => [p.cut_out, p.cut_in])];
  };
  // Presses a key beside a word, and checks that nothing came back.
  const press = async (key, text) => {
    const before = await goes();
    const box = await word(text).boundingBox();
    await page.mouse.click(key === "Delete" ? box.x + 3 : box.x + box.width - 3, box.y + 8);
    await page.keyboard.press(key);
    await until(async () => (await word(text).getAttribute("class")).includes("gone"), `${text} to be cut`);
    const after = await goes();
    for (const [a, b] of before) assert.ok(after.some(([from, to]) => from <= a + 0.001 && to >= b - 0.001), `${key} at ${text}: ${a}..${b} is back: ${JSON.stringify(after)}`);
    assert.deepEqual((await project()).lost, []);
  };
  const undo = async () => {
    const { undo } = await ask("state");
    for (let i = 0; i < undo; i++) await ask("undo");
    await page.reload();
    await page.click("#tab-parts");
    await page.waitForSelector("#words .word");
  };
  const all = [["Delete", "two"], ["Backspace", "three"], ["Delete", "four"], ["Backspace", "five"], ["Backspace", "one"], ["Delete", "right"], ["Backspace", "yes"], ["Delete", "eight"], ["Backspace", "seven"], ["Backspace", "ten"]];

  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  for (const [key, text] of all.slice(0, 5)) await press(key, text);
  ok("next to ums that are only suggested, and to words that are cut already");

  await undo();
  await ask("line", ["um", 0]);
  await undo();
  await ask("line", ["um", 0]);
  await page.reload();
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  for (const [key, text] of all) await press(key, text);
  await shot("beside");
  ok("next to ums that go by themselves, from both sides and between two");

  await undo();
  const ums = (await project()).cuts.filter((c) => c.kind === "um");
  await ask("answer", ums.map((c) => ({ id: c.id, decision: "accepted" })));
  await page.reload();
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  for (const [key, text] of [...all].reverse()) await press(key, text);
  ok("next to accepted ums, in another order");

  // The episode as an earlier version saved it: the words alone go, and not the ums beside them.
  await undo();
  await ask("answer", ums.map((c) => ({ id: c.id, decision: "accepted" })));
  await page.reload();
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  await press("Delete", "two");
  await press("Delete", "eight");
  const files = join(folder, "app", "projects");
  const file = join(files, readdirSync(files)[0]);
  const saved = JSON.parse(readFileSync(file));
  for (const part of saved.parts) {
    // From the middle of the um before it.
    const near = part.said.start / 16000 < 10 ? 2.72 : 20.72;
    part.cut = { ...part.cut, cut_out: Math.round(near * 16000), cut_in: Math.round((near + 0.6) * 16000), fade: 160 };
    part.said = { start: part.cut.cut_out + 3520, end: part.cut.cut_in };
  }
  writeFileSync(file, JSON.stringify(saved));
  await ask("reopen", saved.id);
  await page.reload();
  await page.click("#tab-parts");
  await page.waitForSelector("#lost:not([hidden])");
  const lost = (await project()).lost;
  assert.ok(lost.length >= 2, JSON.stringify(lost));
  assert.match(await page.textContent("#lostone"), new RegExp(`^Lost cut\\? Um at 0:02.* \\(1 of ${lost.length}\\)$`));
  const was = await goes();
  await until(async () => (await page.locator("#strip").boundingBox()).height < 400 && (await page.locator("#words .word").count()) > 5, "the tracks");
  await shot("lost");
  await page.click("#lostkeep");
  await until(async () => (await project()).lost.length === lost.length - 1, "it to be left in");
  assert.deepEqual(await goes(), was);
  await page.keyboard.press("Control+z");
  await until(async () => (await project()).lost.length === lost.length, "it to be listed again");
  await page.click("#lostall");
  await until(async () => (await project()).lost.length === 0, "all to be cut");
  await page.waitForSelector("#lost", { state: "hidden" });
  const now = await goes();
  for (const { from, to } of lost) assert.ok(now.some(([a, b]) => a <= from + 0.001 && b >= to - 0.001), `${from}..${to}`);
  const kept = JSON.parse(readFileSync(join(folder, "app", "before-l12", `${saved.id}.json`)));
  assert.deepEqual(kept.parts, saved.parts, "a copy from before");
  await page.keyboard.press("Control+z");
  await until(async () => (await project()).lost.length === lost.length, "one undo to take it all back");
  assert.deepEqual(await goes(), was);
  ok("cuts that were lost are listed, and nothing changes until the person says so");
});
