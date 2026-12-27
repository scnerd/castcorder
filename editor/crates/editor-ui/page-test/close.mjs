// Cuts close together, listened to on the Transcript tab: each is heard as it was, and then as cut.
//
// node close.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

// Rows of one, two, three and six ums, with little to a lot between them.
const words = [];
let t = 1;
for (const row of [[], [0.2], [0.5, 0.3], [0.9], [1.3, 0.4], [0.2, 0.3, 0.4, 0.2, 0.3], [2]]) {
  const say = (text, long) => {
    words.push([text, t, t + long]);
    t += long + 0.25;
  };
  say("so", 1.2);
  for (const between of row) {
    say("um", 0.4);
    say("then", between);
  }
  say("um", 0.4);
  say("now", 2.5);
}
const { page, ok, ask, project, until, run } = await open("Bread 40", Math.ceil(t + 1), { Ann: words });

await run(async () => {
  await page.waitForSelector("#editor");
  await ask("line", ["um", 0]);
  // Some are accepted by hand, and those play as cut right away.
  const all = (await project()).cuts.filter((c) => c.auto).sort((a, b) => a.cut.cut_out - b.cut.cut_out);
  assert.ok(all.length > 12, `${all.length} ums`);
  await ask("answer", [2, 6].map((i) => ({ id: all[i].id, decision: "accepted" })));
  await page.reload();
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");

  // What the page is about to play from a moment on, in order.
  const plan = (from) =>
    page.evaluate(async (from) => {
      const { route } = await import("/listen.js");
      return [...route(from, () => true)].map(({ kind, from, to, cuts }) => ({ kind, from, to, cuts: cuts.map((c) => c.id) }));
    }, from);
  const cuts = (await project()).cuts.filter((c) => c.kind === "um");
  for (const start of [0, ...cuts.flatMap((c) => [c.cut.cut_out - 0.4, c.cut.cut_in + 0.05])]) {
    const all = await plan(start);
    for (const { id, auto, cut } of cuts.filter((c) => c.cut.cut_out - c.cut.fade / 2 > start)) {
      const has = (s) => s.from < cut.cut_out && s.to > cut.cut_in;
      const mine = all.filter(has).map((s) => `${s.kind}${s.cuts.includes(id) ? " cut" : ""}`);
      const said = mine.join(", ");
      if (auto) assert.equal(said, "before, after cut", `${cut.cut_out} from ${start}`);
      else assert.match(said, /^(before cut, after cut|edit cut)$/, `${cut.cut_out} from ${start}`);
    }
  }
  ok("every one is played before and after, wherever it starts");

  // And what is really played, at two speeds: every one that played as recorded plays as cut next.
  for (const speed of ["1x", "2x"]) {
    await page.getByRole("button", { name: speed, exact: true }).click();
    await ask("listen", [{ from: 0, to: 999, heard: false }]);
    await page.reload();
    await page.click("#tab-parts");
    await page.waitForSelector("#words .word");
    await page.getByRole("button", { name: speed, exact: true }).click();
    await page.evaluate(async () => {
      const parts = await import("/parts.js");
      window.played = [];
      const look = () => {
        const kind = document.querySelector("#which").dataset.kind;
        const at = parts.head();
        const last = window.played.at(-1);
        if (last?.kind === kind) last.to = at;
        else window.played.push({ kind, from: at, to: at });
        requestAnimationFrame(look);
      };
      parts.seek(0);
      look();
    });
    await page.keyboard.press("Space");
    await until(async () => (await page.evaluate(async () => (await import("/parts.js")).head())) > cuts[6].cut.cut_in + 1, "it to play on", 90);
    await page.keyboard.press("Space");
    const played = (await page.evaluate(() => window.played)).filter((s) => s.kind === "before" || s.kind === "after");
    for (const { auto, cut } of cuts.slice(0, 6)) {
      if (!auto) continue;
      const mine = played.filter((s) => s.from < cut.cut_out && s.to > cut.cut_in).map((s) => s.kind);
      assert.deepEqual(mine, ["before", "after"], `${cut.cut_out} at ${speed}: ${JSON.stringify(played)}`);
    }
    const { heard } = await page.evaluate(async () => ({ heard: (await import("/parts.js")).listened() }));
    for (const { cut } of cuts.slice(0, 6)) assert.ok(heard.some(([a, b]) => a <= cut.cut_out && b >= cut.cut_in), "it counts as heard");
  }
  ok("close ones play as one before and one after, and count as heard after that");
});
