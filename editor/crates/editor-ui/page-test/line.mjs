// Where a line is suggested, with an episode that has ums enough to vouch for one.
//
// node line.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const UMS = 110;
const ann = [];
for (let i = 0; i < UMS; i++) {
  const t = 1 + i * 5;
  // The less quiet there is around an um, the lower it scores.
  const quiet = 0.06 + ((i * 37) % 100) / 110;
  const um = t + 1 + quiet;
  ann.push([`so${i}`, t, t + 1], ["um", um, um + 0.4], [`then${i}`, um + 0.4 + quiet, um + 1.3 + quiet]);
}
const { page, ok, shot, ask, project, until, run } = await open("Bread 16", 1 + UMS * 5, { Ann: ann });

await run(async () => {
  await page.waitForSelector("#wave");
  await page.getByText("59 more to accept before a line is suggested").first().waitFor();
  await shot("line-missing");
  // The person accepts what comes out well and rejects the rest.
  const ums = (await project()).cuts.filter((c) => c.kind === "um");
  const scores = ums.map((c) => c.score).sort((a, b) => a - b);
  assert.ok(scores.at(-1) - scores[0] > 0.2, `the scores differ: ${scores[0]} to ${scores.at(-1)}`);
  const good = scores[Math.floor(ums.length * 0.15)];
  for (const { id, score } of ums.slice(0, 95))
    await ask("answer", [{ id, decision: score > good ? "accepted" : "rejected" }]);
  await page.reload();
  const plot = page.locator('[data-kind="um"]');
  await plot.getByText(/Suggested: \d+/).waitFor();
  const { line, trusted } = (await project()).auto.um;
  assert.equal(line, null, "it is only a suggestion");
  assert.ok(trusted.heard >= 59 && trusted.wrong <= 0.05, JSON.stringify(trusted));
  await shot("line-suggested");
  ok("a line is suggested once enough was heard above it");

  await plot.getByRole("button", { name: "Use", exact: true }).click();
  const open = (await project()).cuts.filter((c) => c.kind === "um" && c.decision === "open");
  const above = open.filter((c) => c.score >= trusted.score).length;
  assert.ok(above > 0);
  await until(async () => (await project()).cuts.filter((c) => c.auto).length === above, "the ums above it");
  await page.getByText(`${above} of ${ums.length} auto-accepted`).waitFor();
  await shot("line-set");
  await page.getByLabel("Allow").selectOption("0.01");
  await until(async () => (await project()).auto.um.trusted === null, "nothing to be suggested any more");
  await until(async () => (await plot.getByText(/Suggested: /).count()) === 0, "the page to follow");
  assert.equal((await project()).cuts.filter((c) => c.auto).length, above, "the line stays where it is");
  ok("it is put there by a click, and a stricter suggestion does not move it");

  // On the Transcript tab, one that was only accepted by the line is heard as recorded first, and says so.
  const one = (await project()).cuts.filter((c) => c.auto)[0];
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  const which = page.locator("#which");
  const moment = async () => (await page.textContent("#clock")).split(":").reduce((m, s) => m * 60 + +s, 0);
  const start = async (early = 1) => {
    await page.evaluate(async (t) => (await import("/parts.js")).seek(t), one.cut.cut_out - early);
    await page.keyboard.press("Space");
  };
  await start(3);
  await page.getByText("Next: a new cut, before and after").waitFor();
  await shot("line-soon");
  await page.getByText("Before: as recorded").waitFor();
  assert.ok(await page.locator(".word.plain").count(), "what is heard is not struck out");
  await shot("line-before");
  await page.getByText("After: with it cut").waitFor();
  assert.equal(await page.locator(".word.plain").count(), 0);
  await shot("line-after");
  await until(async () => (await moment()) > one.cut.cut_in + 0.3, "the cut to be heard");
  await page.keyboard.press("Space");
  await start();
  await until(async () => (await page.textContent("#again")).startsWith("Pause"), "it to play");
  await page.waitForTimeout(700);
  assert.ok(await which.isHidden(), "it is only heard cut after that");
  await page.keyboard.press("Space");
  // One that was left while it played as recorded was not heard: it starts over, however it was left.
  const third = (await project()).cuts.filter((c) => c.auto && c.cut.cut_out > one.cut.cut_in + 16)[0];
  await page.evaluate(async (t) => (await import("/parts.js")).seek(t), third.cut.cut_out - 1);
  await page.keyboard.press("Space");
  for (const key of ["Space", "]"]) {
    await until(async () => (await moment()) > third.cut.cut_in, "it to be past the cut");
    assert.match(await which.textContent(), /^Before/);
    await page.keyboard.press(key);
    if (key === "Space") await page.keyboard.press(key);
    await until(async () => (await moment()) < third.cut.cut_out, "it to start over");
    assert.match(await which.textContent(), /^Before/);
  }
  await page.getByText("After: with it cut").waitFor();
  await page.waitForTimeout(2500);
  await page.getByText("Next: a cut, at 1x").or(page.getByText("Next: a new cut")).waitFor();
  await page.keyboard.press("Space");
  await page.keyboard.press("[");
  // Another one: straight on to how it is cut.
  const other = (await project()).cuts.filter((c) => c.auto && c.cut.cut_out > one.cut.cut_in + 8)[0];
  await page.evaluate(async (t) => (await import("/parts.js")).seek(t), other.cut.cut_out - 1);
  await page.keyboard.press("Space");
  await page.getByText("Before: as recorded").waitFor();
  await page.keyboard.press("2");
  await until(() => which.isHidden(), "it to be played with it cut");
  await page.keyboard.press("Space");
  ok("a cut that nobody heard plays before and after, and says which");
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  await page.keyboard.press("z");
  await until(async () => (await project()).cuts.filter((c) => c.auto).length === 0, "undo");
  ok("undo takes the line away again");
});
