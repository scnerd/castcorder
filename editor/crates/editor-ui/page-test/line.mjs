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
  await page.getByText("59 more accepted ums until a line can be suggested").waitFor();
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

  await plot.getByRole("button", { name: "Put the line there" }).click();
  const open = (await project()).cuts.filter((c) => c.kind === "um" && c.decision === "open");
  const above = open.filter((c) => c.score >= trusted.score).length;
  assert.ok(above > 0);
  await until(async () => (await project()).cuts.filter((c) => c.auto).length === above, "the ums above it");
  await page.getByText(`${above} of ${ums.length} accepted automatically`).waitFor();
  await shot("line-set");
  await page.getByLabel("Suggest a line with at most").selectOption("0.01");
  await until(async () => (await project()).auto.um.trusted === null, "nothing to be suggested any more");
  await until(async () => (await plot.getByText(/Suggested/).count()) === 0, "the page to follow");
  assert.equal((await project()).cuts.filter((c) => c.auto).length, above, "the line stays where it is");
  ok("it is put there by a click, and a stricter suggestion does not move it");
  await page.keyboard.press("z");
  await until(async () => (await project()).cuts.filter((c) => c.auto).length === 0, "undo");
  ok("undo takes the line away again");
});
