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
const { page, lit, ok, shot, project, until, folder } = app;
await app.run(async () => {
  const where = () => page.textContent("#where");
  const at = (n, title) => until(async () => (await where()).startsWith(`Part ${n} of 3: ${title}`), title);
  const stopped = () => until(async () => (await page.textContent("#again")).startsWith("Play"), "the end", 15);
  const word = (text) => page.locator("#words .word", { hasText: new RegExp(`^${text.replace(/[?.]/g, "\\$&")}$`) }).first();
  const marked = (mark) => page.evaluate((mark) => [...document.querySelectorAll(`.word.${mark}`)].map((w) => w.textContent).join(" "), mark);
  const saying = async (...words) => {
    const said = [];
    await until(async () => said.push(...(await lit())) && words.every((w) => said.includes(w)), words.join(" "), 8);
  };
  await at(1, "Before the show");
  await page.waitForSelector(".word.maybe");
  await shot("parts");
  assert.equal(await page.locator(".word.maybe").count(), 24);
  assert.equal(await page.locator(".edge").count(), 2);
  ok("the longer parts are shown first, one at a time");

  // The question belongs in the show after all: the part ends before Ben answers.
  await word("now?").click({ position: { x: 3, y: 8 } });
  await page.keyboard.press("Space");
  await saying("now?", "Much");
  ok("a word that is clicked is where playing starts, and the words light up as they are said");
  await page.keyboard.press("Space");
  await stopped();
  // Selected from one word to another, and left in.
  await word("Much").click();
  await word("you.").click({ modifiers: ["Shift"] });
  assert.equal(await marked("sel"), "Much better, thank you.");
  await shot("words-selected");
  assert.equal(await page.textContent("#acc"), "Cut wordsEnter");
  await word("better,").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Put back" }).click();
  await until(async () => (await project()).parts[0].said[1] < 5, "the edge to move");
  await until(async () => (await marked("maybe")).startsWith("Is my microphone any better now? The thing"), "the words to follow");
  assert.equal((await project()).parts[0].choice, "open");
  await page.locator("#after[aria-pressed=true]").waitFor();
  await page.keyboard.press("Space");
  await stopped();
  const edge = await page.locator('.edge[data-edge="cut_in"]').boundingBox();
  const to = await word("thank").boundingBox();
  await page.mouse.move(edge.x + 3, edge.y + 8);
  await page.mouse.down();
  await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, { steps: 4 });
  await until(async () => (await page.locator(".word.maybe").count()) > 21, "the words to follow the edge");
  await page.mouse.up();
  await until(async () => (await project()).parts[0].said[1] > 5, "the edge to move back");
  await page.locator("#after[aria-pressed=true]").waitFor();
  await page.keyboard.press("Space");
  await stopped();
  ok("words that are selected stay, and an edge is dragged through the words");

  assert.ok(await page.locator("#new").isVisible());
  await page.keyboard.press("2");
  await saying("you.");
  await page.keyboard.press("Space");
  await stopped();
  assert.equal((await project()).parts[0].heard, false);
  await page.keyboard.press("n");
  await at(2, "Said again right after");
  await page.locator("#before[aria-pressed=true]").waitFor();
  await page.locator(".word.now").first().waitFor();
  await shot("parts-playing");
  await until(async () => (await project()).parts[1].heard, "the part to be heard", 20);
  await page.locator("#after[aria-pressed=true]").waitFor();
  await page.locator("#new").waitFor({ state: "hidden" });
  await stopped();
  ok("the next one plays by itself, as recorded and then with it cut");
  await page.keyboard.press("p");
  await at(1, "Before the show");
  assert.ok(await page.locator("#new").isVisible());
  await page.locator("#before[aria-pressed=true]").waitFor();
  await page.keyboard.press("Space");
  await stopped();

  const wave = await page.locator("#strip").boundingBox();
  const [part] = (await project()).parts;
  await page.locator("#strip").hover();
  await page.keyboard.down("Control");
  await page.mouse.wheel(0, 200);
  await page.keyboard.up("Control");
  const seen = await page.evaluate(async () => (await import("/strip.js")).view());
  const x = (t) => wave.x + ((t - seen.from) / (seen.to - seen.from)) * wave.width;
  await page.mouse.move(x(part.cut_in), wave.y + 30);
  await page.mouse.down();
  await page.mouse.move(x(17.3), wave.y + 30, { steps: 4 });
  await page.mouse.up();
  await until(async () => (await project()).parts[0].cut_in > 16, "the dragged edge");
  await page.getByRole("button", { name: "Undo" }).click();
  await until(async () => (await project()).parts[0].cut_in === part.cut_in, "the edge to go back");
  assert.equal((await project()).parts[1].heard, true, "that stays heard");
  ok("an edge can be dragged on the waveforms");
  const choices = async () => (await project()).parts.map((p) => p.choice).join(" ");
  await page.keyboard.press("Enter");
  await until(async () => (await choices()) === "cut open open", "the first cut");
  await at(2, "Said again right after");
  await page.keyboard.press("o");
  await until(async () => (await choices()) === "cut outtake open", "the outtake");
  await at(3, "After the show");
  await page.keyboard.press("m");
  await until(async () => (await page.locator("#when").textContent()) !== "", "the marker");
  await page.locator("#note").fill("come back here");
  await page.keyboard.press("Tab");
  await until(async () => (await project()).parts[2].marker === "come back here", "the marker");
  await shot("parts-marked");
  await page.click("#rej");
  await until(async () => (await choices()) === "cut outtake keep", "the last to stay");
  await page.getByText("All longer parts answered").waitFor();
  await shot("parts-done");
  ok("each part can go, stay, or be saved as an outtake, and the next one follows");
  await page.keyboard.press("p");
  await at(3, "After the show");
  await page.getByText("Kept.").waitFor();
  await page.keyboard.press("p");
  await at(2, "Said again right after");
  await page.locator('#out[aria-pressed="true"]').waitFor();
  ok("an answered one can be gone back to, and says what was answered");
  const { cuts, parts } = await project();
  assert.ok(cuts.every((c) => parts.slice(0, 2).every((p) => c.cut.cut_in < p.cut_out || c.cut.cut_out > p.cut_in)));
  ok("small cuts inside a part that goes are not asked about");

  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  await shot("after-parts");
  await page.click("#tab-write");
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
  await page.click("#tab-parts");
  await page.getByText("No longer parts").waitFor();
  await shot("no-parts");
  await page.getByText("Language model", { exact: true }).click();
  await page.fill("#helper-url", "http://127.0.0.1:1/v1");
  await page.getByRole("button", { name: "Get suggestions", exact: true }).click();
  await page.locator("#say", { hasText: "cannot be reached" }).waitFor();
  ok("a model that is not there is explained");
  await page.getByText("Language model", { exact: true }).click();
  await page.fill("#helper-url", `http://127.0.0.1:${model.address().port}/v1/`);
  await page.fill("#helper-model", "mine");
  await page.fill("#helper-key", "secret");
  await page.getByRole("button", { name: "Get suggestions", exact: true }).click();
  await page.getByText("Ann sneezes into the flour").waitFor();
  await shot("helper");
  assert.deepEqual(asked.map((a) => [a.body.model, a.path, a.key]), [["mine", "/v1/chat/completions", "Bearer secret"]]);
  const [part] = (await project()).parts;
  assert.equal(part.kind, "outtake");
  assert.ok(part.cut_out > 3 && part.cut_out < 12 && part.cut_in > 14 && part.cut_in < 25);
  ok("what a language model finds is shown like the rest");
  await until(async () => (await project()).parts.length === 1, "one part");
  if (!(await page.locator("#tune").isVisible())) await page.click("#settings");
  await page.getByRole("button", { name: "Set show start" }).click();
  await until(async () => (await page.textContent("#where")).startsWith("Part 1 of 2: Before the show"), "it to be shown");
  assert.ok(await page.getByRole("button", { name: "Set show start" }).isHidden());
  ok("the person can say where the show starts");
});
model.close();

// Six minutes of chatter before the show.
const chat = Array.from({ length: 180 }, (_, i) => [`chat${i}`, 2 + i * 1.8, 2.5 + i * 1.8]);
const long = await open("Bread 16", 400, { Ann: [...chat, ...speak(340, "Hello and welcome to the bread show."), ...speak(350, "Rye.")] });
await long.run(async () => {
  const { page, lit, ok, shot, ask, project, until } = long;
  // The person has pointed out where the show starts.
  await page.waitForSelector("#wave");
  await ask("part", { part: { new: "before" }, from: 0, to: 325 });
  await page.reload();
  await page.click("#tab-parts");
  await page.locator(".word.maybe").first().waitFor();
  const [part] = (await project()).parts;
  assert.ok(part.cut_in - part.cut_out > 300);
  assert.equal(await page.locator(".word.maybe:visible").count(), 90);
  await shot("long-part");
  await page.keyboard.press("3");
  const said = [];
  await until(async () => {
    said.push(...(await lit()));
    return (await page.textContent("#again")).startsWith("Play") && said.length > 2;
  }, "its start, its end and the episode without it", 40);
  assert.ok(said.includes("chat2") && said.includes("chat179") && said.includes("Hello"), said.join(" "));
  assert.ok(!said.includes("chat90"));
  assert.equal(await page.locator(".word.maybe:visible").count(), 90, "the middle stays folded");
  assert.equal((await project()).parts[0].heard, true);
  ok("of a long part, the start and the end are played");
  await page.getByRole("button", { name: /^\.\.\. 2 min .* more$/ }).click();
  assert.equal(await page.locator(".word.maybe:visible").count(), 180);
  ok("the words in the middle of it are folded until they are asked for");
});
