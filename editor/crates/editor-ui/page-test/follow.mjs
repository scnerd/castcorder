// A session's cut copy follows every answer, until the person makes it their own.
//
// node follow.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { RATE, open } from "./app.mjs";

const LONG = 60;
const say = [["one", 1, 4], ["um", 4.6, 5], ["two", 5.6, 12], ["um", 20, 20.4], ["three", 21, 30], ["um", 40, 40.4], ["four", 41, 58]];
const { page, ok, shot, ask, until, recordings, run } = await open("Bread 20", LONG, { Ann: say }, false);
const n = LONG * RATE;
const session = join(recordings, "Bread 20.sesx");
const text = `<sesx><session sampleRate="${RATE}" duration="${n}"><tracks>
  <audioTrack id="1"><trackParameters><name>Ann</name></trackParameters>
  <audioClip id="0" fileID="0" startPoint="0" endPoint="${n}" sourceInPoint="0" sourceOutPoint="${n}" zOrder="0" crossFadeHeadClipID="-1" crossFadeTailClipID="-1">
  <fadeIn startPoint="0" endPoint="0" shape="1" type="log"/><fadeOut startPoint="${n}" endPoint="${n}" shape="1" type="log"/></audioClip></audioTrack>
  </tracks><xmpMetadata><![CDATA[<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmpDM="http://ns.adobe.com/xmp/1.0/DynamicMedia/"><xmpDM:Tracks><rdf:Bag><rdf:li rdf:parseType="Resource"><xmpDM:trackType>Cue</xmpDM:trackType><xmpDM:frameRate>f${RATE}</xmpDM:frameRate></rdf:li></rdf:Bag></xmpDM:Tracks></rdf:Description></rdf:RDF></x:xmpmeta>]]></xmpMetadata></session><files><file id="0" absolutePath="E:\\gone\\Ann.wav" relativePath="Ann.wav"/></files></sesx>`;
writeFileSync(session, text);

await run(async () => {
  await ask("open", [session]);
  await page.reload();
  await page.getByRole("button", { name: "Find cuts" }).click();
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  const copy = (n = "") => join(recordings, `Bread 20 - tightened${n}.sesx`);
  const clips = (path) => (existsSync(path) ? readFileSync(path, "utf8").match(/<audioClip /g).length : 0);
  const wait = (path, count) => until(() => clips(path) === count, `${count} clips in ${path}`, 10);
  await page.waitForTimeout(1500);
  assert.ok(!existsSync(copy()), "nothing is written before the first answer");
  await page.keyboard.press("Enter");
  await wait(copy(), 2);
  await page.locator("#tally", { hasText: "also in the cut copy" }).waitFor();
  ok("the cut copy is there after the first answer");
  await until(async () => /^Cut 2/.test(await page.textContent("#where")), "the next one");
  await page.keyboard.press("Enter");
  await wait(copy(), 3);
  await page.keyboard.press("z");
  await wait(copy(), 2);
  ok("it follows the next answer, and undo");

  await page.click("#tab-write");
  await page.getByText("The cut copy has everything").waitFor();
  assert.equal((await page.textContent("#write-up .path")).trim(), copy());
  await shot("follow");

  // Saved in Audition, it is the person's.
  const theirs = readFileSync(copy(), "utf8") + "<!-- mine -->";
  writeFileSync(copy(), theirs);
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  await page.keyboard.press("Enter");
  await wait(copy(" 2"), 3);
  assert.equal(readFileSync(copy(), "utf8"), theirs);
  await page.locator("#say", { hasText: "You changed the cut copy yourself" }).waitFor();
  await page.click("#tab-write");
  await page.getByText("You changed Bread 20 - tightened.sesx yourself").waitFor();
  assert.equal(await page.inputValue("#to"), copy(" 3"), "a name that is free");
  await shot("follow-left");
  ok("a copy that the person changed is left alone, and another goes on");

  await page.getByRole("button", { name: "Start another copy" }).click();
  await wait(copy(" 3"), 3);
  await page.locator("#follow").uncheck();
  await page.locator("#write").waitFor();
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  await page.keyboard.press("z");
  await page.waitForTimeout(1500);
  assert.equal(clips(copy(" 3")), 3);
  await page.locator("#tally", { hasText: "from before your last change" }).waitFor();
  ok("it can be turned off, and the page says what the copy lacks");

  // Saved by hand all the same.
  await page.keyboard.press("Control+s");
  await wait(copy(" 3"), 2);
  await page.locator("#say", { hasText: "Saved Bread 20 - tightened 3.sesx, with 1 cut and" }).waitFor();
  await page.locator("#tally", { hasText: "also in the cut copy" }).waitFor();
  await page.click("#tab-write");
  await page.getByText("The cut copy has everything").waitFor();
  await page.locator("#follow").check();
  await page.click("#save-now");
  await page.locator("#save", { hasText: "Saving..." }).waitFor();
  await page.locator("#save:enabled", { hasText: "Save" }).waitFor();
  ok("it can be saved by hand, whether or not it follows");

  // A save that fails is seen on any tab, until one works out.
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  writeFileSync(session, text.replace("<audioClip ", '<parameterKeyframe sampleOffset="0" value="1"/><audioClip '));
  await page.keyboard.press("Enter");
  await page.locator("#trouble", { hasText: "is not saved: track" }).waitFor();
  await shot("follow-trouble");
  await page.click("#tab-parts");
  assert.ok(await page.locator("#trouble").isVisible());
  assert.equal(clips(copy(" 3")), 2);
  writeFileSync(session, text);
  await page.getByRole("button", { name: "Try again" }).click();
  await wait(copy(" 3"), 3);
  await page.locator("#trouble").waitFor({ state: "hidden" });
  ok("a save that fails says so by itself, and can be tried again");
  assert.equal(readFileSync(session, "utf8"), text);
  ok("the session itself never changes");
});
