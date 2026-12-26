// What a session leaves out of a track, or has muted, is not heard and is seen to be left out (V3).
//
// node gaps.mjs [SCREENSHOT_FOLDER]
import assert from "node:assert/strict";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { RATE, open } from "./app.mjs";

const LONG = 40;
const { page, ok, shot, ask, project, until, recordings, run } = await open("Bread 60", LONG, {
  Ann: [["one", 1, 4], ["um", 4.6, 5], ["two", 5.6, 9], ["creak", 14, 15], ["three", 22, 30]],
  Ben: [["four", 10, 13], ["five", 16, 21]],
}, false);
const at = (t) => Math.round(t * RATE);
const clip = (id, file, from, to) => `<audioClip id="${id}" fileID="${file}" startPoint="${at(from)}" endPoint="${at(to)}" sourceInPoint="${at(from)}" sourceOutPoint="${at(to)}" zOrder="${id}" crossFadeHeadClipID="-1" crossFadeTailClipID="-1">
  <fadeIn startPoint="0" endPoint="0" shape="1" type="log"/><fadeOut startPoint="${at(to - from)}" endPoint="${at(to - from)}" shape="1" type="log"/></audioClip>`;
const track = (id, name, muted, ...clips) => `<audioTrack id="${id}"><trackParameters><name>${name}</name></trackParameters><trackAudioParameters>
  <component componentID="Audition.Mute" id="trackMute" name="Mute" powered="true"><parameter index="1" name="mute" parameterValue="${muted}"/></component></trackAudioParameters>${clips.join("")}</audioTrack>`;
const session = join(recordings, "Bread 60.sesx");
writeFileSync(session, `<sesx><session sampleRate="${RATE}" duration="${at(LONG)}"><tracks>
  ${track(1, "Ann", 0, clip(0, 0, 0.5, 9.5), clip(1, 0, 21.5, 31))}
  ${track(2, "Ann spare", 1, clip(0, 0, 0, LONG))}
  ${track(3, "Ben", 0, clip(0, 1, 9.5, 13.5), clip(1, 1, 15.5, 21.5))}
  </tracks><xmpMetadata><![CDATA[<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmpDM="http://ns.adobe.com/xmp/1.0/DynamicMedia/"><xmpDM:Tracks><rdf:Bag><rdf:li rdf:parseType="Resource"><xmpDM:trackType>Cue</xmpDM:trackType><xmpDM:frameRate>f${RATE}</xmpDM:frameRate></rdf:li></rdf:Bag></xmpDM:Tracks></rdf:Description></rdf:RDF></x:xmpmeta>]]></xmpMetadata></session><files><file id="0" absolutePath="E:\\gone\\Ann.wav" relativePath="Ann.wav"/><file id="1" absolutePath="E:\\gone\\Ben.wav" relativePath="Ben.wav"/></files></sesx>`);

await run(async () => {
  await ask("open", [session]);
  await page.reload();
  await page.getByRole("button", { name: "Find cuts" }).click();
  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  assert.ok((await project()).cuts.every((c) => c.who !== "Ann spare"));
  assert.deepEqual((await ask("gaps")).map((g) => g.length), [3, 1, 3]);
  await page.locator("#tip", { hasText: "Hatched parts are silent" }).waitFor();
  await page.getByRole("button", { name: "Got it" }).click();
  await shot("gaps-cuts");
  await page.click("#settings");
  await page.click("#tab-parts");
  await page.waitForSelector("#words .word");
  assert.equal(await page.locator("#words .word", { hasText: "creak" }).count(), 0);
  assert.equal(await page.locator("#words .word", { hasText: "um" }).count(), 1, "the spare track says nothing");
  await page.locator("#words .word", { hasText: "four" }).click();
  await until(async () => (await page.locator("#strip").boundingBox()).height < 400, "the tracks");
  await shot("gaps-transcript");
  ok("what is not in the session is not heard, and is seen as empty");

  await page.click("#tab-cuts");
  await page.waitForSelector("#wave");
  await page.keyboard.press("Enter");
  const copy = join(recordings, "Bread 60 - tightened.sesx");
  await until(() => existsSync(copy) && readFileSync(copy, "utf8").match(/<audioClip /g).length === 7, "the copy", 10);
  ok("the muted track is cut with the others in the copy");
});
