// Speakers go together in a cut until they are unlocked. Then each has its own edges and all still
// lose the same time (T6), or only the one who says the um is silenced (T7).
//
// node apart.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { RATE, open } from "./app.mjs";

const { page, ok, shot, project, until, folder, run } = await open("Bread 20", 40, {
  Ann: [["one", 1, 3], ["um", 4, 4.5], ["two", 5.5, 8], ["um", 20, 20.5], ["three", 21.4, 24]],
  // Laughs just after the first um starts to be cut, and talks over all of the second.
  Ben: [["ha", 4.75, 5.3], ["yes", 9, 12], ["well", 18.5, 21], ["no", 26, 38]],
});

await run(async () => {
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  await page.click("#settings");
  await page.evaluate(() => {
    self.heard = [];
    const start = AudioBufferSourceNode.prototype.start;
    AudioBufferSourceNode.prototype.start = function (...args) {
      self.heard.push([...this.buffer.getChannelData(0)]);
      return start.apply(this, args);
    };
  });
  const at = () => page.textContent("#where");
  const first = async () => (await project()).cuts.find((c) => c.cut.cut_out < 6 && c.kind === "um");
  const second = async () => (await project()).cuts.find((c) => c.cut.cut_out > 15 && c.who === "Ann");
  const pressed = (id) => page.getAttribute(`#${id}`, "aria-pressed");
  const goTo = async (what) => {
    for (let i = 0; i < 9 && !what.test(await at()); i++) {
      const was = await at();
      await page.keyboard.press("ArrowRight");
      await until(async () => (await at()) !== was, "the next one");
    }
    assert.match(await at(), what);
  };
  assert.equal(await pressed("alike"), "true");
  assert.equal(await page.isVisible("#fit"), false);

  // Dragged on Ben's row, by `by` seconds.
  const drag = async (by) => {
    const spot = await page.evaluate(() => {
      const wave = document.getElementById("wave").getBoundingClientRect();
      return { left: wave.left, top: wave.top, wide: wave.width, tall: wave.height };
    });
    const cut = (await first()).cut;
    const own = (await first()).own.Ben?.by ?? 0;
    const scale = await page.evaluate(() => self.view);
    const x = (t) => spot.left + ((t - scale.from) / (scale.to - scale.from)) * spot.wide;
    const y = spot.top + spot.tall - 30;
    await page.mouse.move(x(cut.cut_out + own), y);
    await page.mouse.down();
    await page.mouse.move(x(cut.cut_out + own + by / 2), y);
    await page.mouse.move(x(cut.cut_out + own + by), y);
    await page.mouse.up();
  };
  // What is shown goes from half a second or so before what is played.
  const see = async () => {
    await page.evaluate(async () => {
      const { seen } = await import("/pass.js");
      self.view = seen();
    });
  };
  const was = await first();
  await see();
  await page.keyboard.press("u");
  await until(async () => (await pressed("apart")) === "true", "them to be unlocked");
  await shot("apart");
  await drag(0.8);
  await until(async () => (await first()).own.Ben, "Ben's own edges");
  let now = await first();
  assert.ok(Math.abs(now.own.Ben.by - 0.8) < 0.03, `${now.own.Ben.by}`);
  assert.deepEqual(now.cut, was.cut, "Ann's stay where they were");
  await until(async () => /Ben 0\.\d+ s later/.test(await page.textContent("#how")), "it to be said");
  await shot("apart-moved");
  ok("one speaker's edges are dragged by themselves once unlocked");

  // Finding a quiet place keeps all of the laugh.
  await page.keyboard.press("f");
  await until(async () => (await first()).own.Ben.by !== now.own.Ben.by, "a quiet place");
  now = await first();
  const there = [now.cut.cut_out + now.own.Ben.by, now.cut.cut_in + now.own.Ben.by];
  assert.ok(there[1] <= 4.76 || there[0] >= 5.29, `${there}`);
  await page.waitForTimeout(300);
  await shot("apart-quiet");

  // What is played is what is written, and both are as long as each other.
  await page.evaluate(() => (self.heard = []));
  await page.keyboard.press("2");
  await until(() => page.evaluate(() => self.heard.length === 1), "it to play", 12);
  const [played] = await page.evaluate(() => self.heard);
  const start = await page.evaluate(async () => (await import("/pass.js")).seen().start);
  const before = await at();
  await page.keyboard.press("Enter");
  await until(async () => (await first()).decision === "accepted", "it to be accepted");
  await until(async () => (await at()) !== before, "the next one to come up");

  await goTo(/while someone else talks/);
  assert.ok((await second()).quiet);
  assert.equal(await pressed("quiet"), "true");
  await page.waitForTimeout(400);
  await shot("silenced");
  await page.keyboard.press("q");
  await until(async () => !(await second()).quiet, "it to be a cut");
  await page.keyboard.press("q");
  await until(async () => (await second()).quiet, "it to be silenced again");
  await page.keyboard.press("Enter");
  await until(async () => (await second()).decision === "accepted", "that to be accepted");
  ok("an um under someone else's talk is only silenced, and can be cut instead");

  await page.click("#tab-write");
  await page.click("#write");
  await page.waitForSelector("#written");
  const track = (name) => {
    const wav = readFileSync(join(folder, "Bread 20", "Bread 20 - tightened", `${name} - edited.wav`));
    const at = wav.indexOf("data") + 8;
    return Float64Array.from({ length: (wav.length - at) / 2 }, (_, i) => wav.readInt16LE(at + i * 2) / 32768);
  };
  const [ann, ben] = [track("Ann"), track("Ben")];
  assert.equal(ann.length, ben.length);
  assert.equal(ann.length, 40 * RATE - Math.round((now.cut.cut_in - now.cut.cut_out) * RATE));
  const from = Math.round(start * RATE);
  let far = 0;
  for (let i = 100; i < played.length - 100; i++) far = Math.max(far, Math.abs(played[i] - ann[from + i] - ben[from + i]));
  assert.ok(far < 0.0002, `the sound is off by ${far}`);
  ok("what is played is what is written, with everyone in step");

  // Locked again, all go together, and undo brings the rest back.
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  await goTo(/^Cuts? 1\b/).catch(() => {});
  for (let i = 0; i < 9 && !/^Cuts? 1\b/.test(await at()); i++) {
    const was = await at();
    await page.keyboard.press("ArrowLeft");
    await until(async () => (await at()) !== was, "the one before");
  }
  await page.click("#alike");
  await until(async () => !(await first()).own.Ben, "them to go together again");
  await page.keyboard.press("z");
  await until(async () => (await first()).own.Ben, "undo to bring it back");
  ok("locking puts them together again, and is undone");
});
