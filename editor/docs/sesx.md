# How Audition sessions work, as far as we know

Adobe does not document `.sesx`. This is what reading sessions from Audition 26 and 27 showed.
**Seen** means every session looked at agreed. Anything else says so. `editor-sesx` refuses what
is unknown instead of guessing.

## Layout

UTF-8 XML with a byte order mark and a `<!DOCTYPE sesx>`. Under `session`: `tracks` (audio tracks,
buses, one master), `xmpMetadata`, `clipGroups`. Beside it: `files`, which clips point into.

- Every position is a whole sample at `session/@sampleRate`. Seen.
- `session/@duration` can be longer than the content. We shorten it by the time removed, which is
  our choice.
- A file has an `absolutePath` and a `relativePath`. Which one wins is unknown, so a cut copy is
  written in the original's folder, where both stay right.
- All sources seen ran at the session's rate. How others count is unknown: refused.

## Clips

- `startPoint..endPoint` is the place on the timeline, `sourceInPoint..sourceOutPoint` the part of
  the file. Both half-open and equally long, give or take one sample of rounding. Seen. Looped, stretched and time-locked clips were
  never seen: refused.
- `id` is unique within its track only. Seen.
- `componentGuid` is unique in the whole file. Seen. Audition 27 opens a
  session with repeats and leaves them; whether they do harm later is unknown. Every
  piece after the first gets new ones, and mentions inside the clip change with them.
- `zOrder`: the later side of a linked crossfade is always the higher. Seen.

## Fades

- `fadeIn` and `fadeOut` are always there. Their points count from the clip's own start. Seen.
- Fade points can be stale and lie past the clip's end. Seen on some clips. We count only the part
  inside the clip, which is a guess: nobody can hear the rest.
- A crossfade is an overlap of two clips, linked both ways by `crossFadeTailClipID` and
  `crossFadeHeadClipID` (`-1` is none). Hard joins touch and are not linked. Seen. A few
  links go one way only; we leave those as they are.
- `type` was always `log`. `shape` 19 out and 18 in are the commonest. The formula is unknown.

## Automation

- Clip keyframes count from the start of the **source file**. Thin evidence: they are copied
  unchanged, which is also what Audition does when a clip is split.
- Automation on a track itself was never seen, so how it counts time is unknown: refused.
- Ducking keyframes under music may be out of date after a cut until Audition redoes them. A guess.

## Markers

They sit in the XMP packet in `xmpMetadata`, in the list whose `trackType` is `Cue`. `startTime`
counts in the list's `frameRate`, so `f48000` is samples at 48 kHz.

Seen only in 44.1 kHz sessions. 48 kHz sessions without markers also declare `f44100`, so when we
add the first marker we declare the session's own rate: the number is then right whether Audition
goes by the declared rate or always counts samples. Audition 27 keeps that rate and number; where
it draws the marker is not yet confirmed.

Those are session markers, which stay put when clips move. **Clip markers** belong to the audio file
and follow every clip that plays it. For a FLAC, Audition 25.3 keeps them in `NAME.xmp` beside
`NAME.flac`, in the same kind of list, with `startTime` in samples from the start of the file. Seen.
For a WAV we write `cue ` and `LIST adtl` chunks, which is the common way; not seen from Audition.

## Files and groups

- `file` has a `mediaHandler` and `importerPrivateSettings` that depend on the format, so a copy of a
  recording keeps its format. Seen.
- Audition draws a clip marker's name to the right of it, and a later clip covers it, so a marker
  just before a join cannot be read. Seen.
- With groups active, splitting at the playhead cuts every clip of the group there and puts the right
  side in a new one. Dragging a clip moves its whole group, and crossfades are made where clips come
  to overlap. The menu's Suspend Groups turns all of that off. Seen.
- In a finished edit a clip group is nearly always one stretch between two cuts, on every track. We
  put every piece in the group its clip was in.

## Checked in Audition

Audition 27.0.1 opened a cut copy from `editor-sesx` without complaint, and the backup it wrote on
opening had every clip, fade, link, group and marker as we wrote them.
