// The editor fits its window, however large that is: nothing is out of sight without a sign of it.
//
// node fit.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { open } from "./app.mjs";

const say = (who) =>
  Array.from({ length: 20 }, (_, i) => {
    const at = 1 + i * 6 + who * 1.3 + (who === 2 ? (i % 4) / 3 : 0);
    return [i % 3 === who ? "um" : `word${who}${i}`, at, at + 0.7];
  });
const { page, ok, shot, ask, project, until, run } = await open("Bread 17", 130, { Ann: say(0), Ben: say(1), Cat: say(2) });

await run(async () => {
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  // How much of each does not fit: the page, the tracks and the words beside them.
  const over = () =>
    page.evaluate(() => {
      const past = (node) => node.scrollHeight - node.clientHeight;
      const all = ["bench", "stage", "side"].map((id) => past(document.getElementById(id)));
      return Math.max(past(document.documentElement), ...all);
    });
  // The two lanes together, and the room there is for them.
  const lanes = () =>
    page.evaluate(() => {
      const high = (id) => document.getElementById(id).clientHeight;
      return [high("l1") + high("l2"), high("stage")];
    });
  for (const settings of [false, true]) {
    if ((await page.locator("#tune").isVisible()) !== settings) await page.click("#settings");
    for (const [width, height] of [[1000, 680], [1280, 720], [1280, 860], [1600, 1000], [2560, 1300]]) {
      const size = `${width} x ${height}${settings ? " with settings" : ""}`;
      await page.setViewportSize({ width, height });
      await until(async () => (await over()) <= 0, `everything to fit ${size}`);
      await until(async () => {
        const [used, room] = await lanes();
        return used > room - 24;
      }, `the tracks to fill ${size}`);
      for (const id of ["#acc", "#scores .plot:not([hidden]) input", "#res", "#tab-write"])
        await page.locator(id).first().click({ trial: true });
      await shot(`fit-${width}x${height}${settings ? "-settings" : ""}`);
    }
  }
  ok("the cuts fit windows of every size, and use all of them");

  // The settings are longer than most windows, and show it.
  await page.setViewportSize({ width: 1280, height: 720 });
  await page.locator("#tune.more").waitFor();
  await page.locator("#tune").evaluate((node) => (node.scrollTop = node.scrollHeight));
  await page.locator("#tune:not(.more)").waitFor();
  await page.getByText("How cuts are played").click({ trial: true });
  ok("a panel that goes on below its edge fades out there");

  // With every cut answered, what is said then is not under the settings.
  for (const { id } of (await project()).cuts) await ask("answer", [{ id, decision: "rejected" }]);
  await page.reload();
  await page.getByText("No cuts left to go through").waitFor();
  if (!(await page.locator("#tune").isVisible())) await page.click("#settings");
  await until(
    () =>
      page.evaluate(() => {
        const box = (id) => document.getElementById(id).getBoundingClientRect();
        return box("done").right <= box("tune").left;
      }),
    "the text to end where the settings start",
  );
  await shot("fit-done");
  ok("nothing is under the settings once every cut is answered");
});

// The longer parts too: only their words scroll.
const talk = (from) => Array.from({ length: 60 }, (_, i) => [`chat${i}`, from + i * 0.5, from + i * 0.5 + 0.4]);
const hello = "Hello and welcome to the bread show.".split(" ").map((w, i) => [w, 40 + i * 0.4, 40.36 + i * 0.4]);
const longer = await open("Bread 18", 130, { Ann: [...talk(2), ...hello, ...talk(50)], Ben: [], Cat: [] });
await longer.run(async () => {
  const { page, ok, shot, until } = longer;
  await page.locator(".word.gone").first().waitFor();
  for (const settings of [false, true]) {
    if ((await page.locator("#tune").isVisible()) !== settings) await page.click("#settings");
    for (const [width, height] of [[1000, 680], [1280, 720], [1511, 1095], [2560, 1300]]) {
      const size = `${width} x ${height}${settings ? " with settings" : ""}`;
      await page.setViewportSize({ width, height });
      await until(
        () =>
          page.evaluate(() => {
            const past = (node) => node.scrollHeight - node.clientHeight;
            const all = [document.documentElement, ...["bench", "one"].map((id) => document.getElementById(id))];
            return Math.max(...all.map(past)) <= 0 && document.getElementById("words").clientHeight > 100;
          }),
        `the longer parts to fit ${size}`,
      );
      for (const id of ["#acc", "#out", "#before", "#last"]) await page.locator(id).click({ trial: true, force: id === "#last" });
      await shot(`fit-parts-${width}x${height}${settings ? "-settings" : ""}`);
    }
  }
  ok("the longer parts fit windows of every size");
});
