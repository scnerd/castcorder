// The longer parts in the real page: chatter around the show, a retake and an outtake.
//
// node parts.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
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
  await page.locator(".word.now", { hasText: "now?" }).waitFor();
  await until(async () => (await page.locator(".word.now").textContent().catch(() => "")) === "Much", "the next word");
  ok("a word that is clicked is played, and the words light up as they are said");
  await page.getByRole("button", { name: "Cut ends here" }).click();
  await until(async () => (await project()).parts[0].said[1] < 5, "the edge to move");
  await page.getByRole("button", { name: "Much", exact: true }).waitFor();
  await until(async () => (await page.locator(".word.gone").count()) === 6, "the words to follow");
  await page.getByRole("button", { name: "thank", exact: true }).click();
  await page.getByRole("button", { name: "Cut ends here" }).click();
  await until(async () => (await project()).parts[0].said[1] > 5, "the edge to move back");
  ok("an edge moves to the word that was picked");

  const nth = (n) => page.locator(".part").nth(n);
  assert.equal(await page.getByText("Not heard yet").count(), 3);
  await nth(1).getByRole("button", { name: "Play as recorded" }).click();
  await nth(1).locator(".word.now").first().waitFor();
  await shot("parts-playing");
  await until(async () => (await project()).parts[1].heard, "the part to be heard", 20);
  await until(async () => (await page.getByText("Not heard yet").count()) === 2, "the badge to go");
  await until(async () => (await page.getByRole("button", { name: "Stop" }).count()) === 0, "the end", 10);
  await nth(0).getByRole("button", { name: "Play with it cut" }).click();
  await nth(0).locator(".word.now", { hasText: "Hello" }).waitFor();
  await page.keyboard.press("Space");
  await until(async () => (await page.getByRole("button", { name: "Stop" }).count()) === 0, "it to stop");
  assert.equal((await project()).parts[0].heard, false);
  ok("every part plays as recorded and with it cut, and says until then that it was not heard");

  const wave = await nth(0).locator("canvas").boundingBox();
  const [part] = (await project()).parts;
  const x = (t) => wave.x + (t / (part.cut_in + 25)) * wave.width;
  await page.mouse.move(x(part.cut_in), wave.y + 30);
  await page.mouse.down();
  await page.mouse.move(x(17.3), wave.y + 30, { steps: 4 });
  await page.mouse.up();
  await until(async () => (await project()).parts[0].cut_in > 16, "the dragged edge");
  await page.getByRole("button", { name: "Undo" }).click();
  await until(async () => (await project()).parts[0].cut_in === part.cut_in, "the edge to go back");
  assert.equal((await project()).parts[1].heard, true, "that stays heard");
  ok("an edge can be dragged on the waveforms");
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
  await nth(2).getByRole("button", { name: "Marker" }).click();
  await nth(2).getByLabel("Note on the marker").fill("come back here");
  await page.keyboard.press("Tab");
  await until(async () => (await project()).parts[2].marker === "come back here", "the marker");
  await shot("parts-marked");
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
  const labels = readFileSync(join(out, "Markers (Audacity labels).txt"), "utf8");
  assert.match(labels, /come back here - After the show, 0:0/);
  ok("a part that stays can have a marker");
});

// A stand-in for the person's own language model, which speaks the same protocol. What a real one
// finds is not tested here.
const asked = [];
const model = createServer((request, response) => {
  let body = "";
  request.on("data", (part) => (body += part));
  request.on("end", () => {
    body = JSON.parse(body);
    if ("reasoning_effort" in body) {
      response.writeHead(400).end('{"error":{"message":"unknown field"}}');
      return;
    }
    asked.push({ body, path: request.url, key: request.headers.authorization });
    const line = body.messages[1].content.split("\n").find((l) => l.includes("sneezed"));
    const n = +line.split(" ")[0];
    const parts = [{ first: n, last: n, kind: "outtake", why: "Ann sneezes into the flour" }];
    const content = `Here you go:\n${JSON.stringify({ parts })}`;
    response.end(JSON.stringify({ choices: [{ message: { content } }] }));
  });
});
await new Promise((done) => model.listen(0, "127.0.0.1", done));
const helped = await open("Bread 14", 40, {
  Ann: [...speak(2, "Flour goes in first."), ...speak(12, "Oh no I sneezed in it."), ...speak(25, "Then the water.")],
});
await helped.run(async () => {
  const { page, ok, shot, project, until } = helped;
  await page.click("#longer");
  await page.getByText("Have a language model look for more").click();
  await page.fill("#helper-url", "http://127.0.0.1:1/v1");
  await page.getByRole("button", { name: "Look for more" }).click();
  await page.locator("#say", { hasText: "cannot be reached" }).waitFor();
  ok("a model that is not there is explained");
  await page.getByText("Have a language model look for more").click();
  await page.fill("#helper-url", `http://127.0.0.1:${model.address().port}/v1/`);
  await page.fill("#helper-model", "mine");
  await page.fill("#helper-key", "secret");
  await page.getByRole("button", { name: "Look for more" }).click();
  await page.getByText("Ann sneezes into the flour").waitFor();
  await shot("helper");
  assert.deepEqual(asked.map((a) => [a.body.model, a.path, a.key]), [["mine", "/v1/chat/completions", "Bearer secret"]]);
  const [part] = (await project()).parts;
  assert.equal(part.kind, "outtake");
  assert.ok(part.cut_out > 3 && part.cut_out < 12 && part.cut_in > 14 && part.cut_in < 25);
  ok("what a language model finds is shown like the rest");
  await until(async () => (await project()).parts.length === 1, "one part");
});
model.close();
