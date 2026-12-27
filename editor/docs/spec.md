# Specification, first version

Prepares a podcast episode for its real edit. It proposes tightening cuts, lets a person check each
one by ear in seconds, and hands a cut copy to their audio editor. It does not replace the edit.

Words in **bold** are defined in [CONTEXT.md](../CONTEXT.md).

## Principles

- **Trust is earned.** Every proposed cut is played by default. The tool gets faster only as the
  person opts in.
- **Configuration over premonition.** No assumed order of work, session layout or style.
- **Do simple, consistent edits well** before adding more kinds.

## Settled

Rules carry an id so tests can name them. Never reuse an id.

### Suggestions and decisions

- **D1** A recording is never changed. An edit is a list of suggestions plus the decisions on them.

- **D2** Accept takes the edit as it stands on screen, not the original suggestion.

- **D3** A marker is independent of the decision: open, accepted and rejected cuts can all carry one.

- **D4** Finding suggestions again never reopens, moves or removes one a person has touched, and
  never proposes the same spot again.

- **D5** Two accepted cuts never collide. Accepting one that would is refused, naming the other.

- **D6** Only proposed cuts can be edited. There is no way to draw a new one, except for where the
  show starts and ends (L4).

- **D7** The app never asks for a choice before the person can see and hear what it does. Setting an
  episode up asks only what the slow work needs. Everything else is chosen beside the timeline, and
  what nobody has touched follows at once.

- **D8** Longer parts, cuts and writing the edit are tabs of one view, open in any order. Every answer
  can be changed on any of them, before and after the edit is written, and undo shows what it took
  back.

- **D9** The editor fits its window. The tracks take whatever room is left, and a list that goes on
  below its edge shows that it does.

- **V2** The tracks show what is heard as waveforms, as the frequencies in it, or as both, the
  frequencies on top. How dark a frequency is goes by how loud it seems to an ear, and compares all
  through a track.

- **V3** What a session leaves out of a track, or has muted, is not heard, not listened to and not
  proposed for a cut, and shows as empty on the track. A track that is muted as a whole is not shown.
  All of it stays in the cut copy, and in step.

### Cuts and time

- **T1** A cut is a cut-out, a cut-in and a fade length, in samples. The fade is centred on both
  edges, so changing its length never changes the episode's length.
- **T2** A cut removes the same time from every track. Clips keep their relative alignment, except
  between the places where an unlocked cut falls on each (T6).
- **T3** Speech is sliced. Music moves with the timeline and is never sliced; a music clip that
  spans a cut stays whole and keeps its start.
- **T4** Outside the fades, every kept sample is identical to the source.
- **T6** The speakers are locked together: a cut falls at the same place on every track. Unlocked, it
  can fall earlier or later on some of them, with a fade of their own, so that a laugh in the way of
  one person's um is kept. It still takes the same time from everyone. A track only says how far from
  the others its cut is, never how long, so they are always in step again after it. The app can look
  for the nearest place where it takes the least of someone, up to 2 s away. Two cuts collide if they
  meet on any track.
- **T7** Instead of being cut, the one who says an um can be silenced for as long as it lasts. That
  takes out no time and changes nobody else's track. An um said while someone else talks is proposed
  like that, unless the show does not want it. It is never accepted unheard, and nothing about joins
  is learned from it.
- **T8** A cut may run into a fade that a clip already has, and never fails for it. A fade that the
  cut takes out is gone. A crossfade of two clips gets shorter, to be over before the cut's own fade
  or to begin after it, so that no more than two clips ever play over each other on a track. Any other
  fade is shortened to make room, or where the cut meets silence, becomes one with the cut's.
- **T9** The side before a cut can fade out for longer or shorter than the side after it fades in. They
  cross over for as long as the shorter of the two, and the rest of the longer one lies in what stays,
  so that a cut takes out the same time whatever its fades are.
- **T5** All exported tracks of one episode have equal length.

### Joins

- **J1** Joins are crossfaded. How long, how close to the next word and how much pause to leave are
  show style, never fixed in code. Where one side of a cut has less recording than the fade needs,
  that track gets a shorter fade; nothing stops short at full level. Where clips on a
  track already lay on top of each other, the longest one sets the fade and the others keep the
  edges they had.

- **J2** A proposed fade does not cross a known audible breath. A breath is kept whole or removed
  whole. The faint end of the um itself is not a breath. A sound no transcribed word
  touches is a breath only if it is short and well under the speaker's usual level.

- **J3** If there is no room for a fade the style allows, the cut is not proposed. Neither is one that would
  collide with a cleaner one. Every um left alone says why.

- **J4** Clips can be made to start a little earlier and end a little later, with the outermost part
  faded, so that no edge is abrupt. How much is show style, and none by default. What a clip already
  played keeps its level. The fade falls in silence where there is any within reach: an edge stops
  short of a breath or a bump, or goes on until it is over, and the fade is shorter where the silence is. An edge also stops halfway to the next
  clip on its track, at the ends of its file, and short of a cut, so nothing that was cut comes
  back. Joins and music are left as they are.

### Pauses

- **Q1** A pause is a stretch in which nobody on any track says anything. One longer than the show
  likes is shortened with a single cut, never past what the **pause curve** asks for. Breaths in it
  stay or go whole. A pause with music under it is left alone. So is one that an um is cut from:
  that cut is made wide enough to shorten it, gets a second one beside it, or is joined with those of other ums in
  the same pause. Once the um is rejected, its
  pause is looked at like any other.

- **Q2** The **gap** around a cut runs from the end of what is said before it to the start of what is
  said after it, by anyone. Ums, breaths and silence are part of the gap. It is known both as
  recorded and as cut, and follows the edges as they are dragged.

- **Q3** A cut that takes out a sound which may have been a word is never proposed with much
  confidence, and its marker says to check it. The marker of an um the transcript is unsure of says
  that instead.

### In and out

- **I1** An Audition session goes in and a cut copy comes out. Everything the cuts do not touch is
  preserved. The original session is never written to.

- **I2** Loose audio files go in and edited tracks come out, one per input track, so the tool is
  useful without Audition.

- **I4** A cut copy carries a marker for each cut, saying what was taken out and how long the gap was
  and is. Markers for what was found and left alone say why. Both can be turned off.
  A cut's marker sits just after the join, where no other clip covers its name.

- **I3** Handoffs are always new files. An existing file is never overwritten, except the cut copy
  that follows the answers (I6). Nothing is written before all of it is known to work out.

- **I6** A session's cut copy follows every answer, written a moment after it and never half. FLACs
  are copied for it once, and then only their marker files change; markers on other clips go on the
  session. The recordings are measured for it once the episode is open, not at the first answer. A
  copy that anyone else has changed is never written to again: another one goes on. This
  can be turned off, and the copy can be saved by hand either way, with a word on when that was and
  what it has. A save that fails is shown on every tab until one works.

- **I5** Markers can also go into the audio, so that they follow their clip through later edits. A
  recording is never written to: the cut copy plays copies that hold the same samples. For a FLAC
  the markers are in an `.xmp` file beside the copy, as Audition has them; for a WAV, inside it.

### Finding ums

- **F1** Ums are found by Whisper, prompted to keep them.

- **F2** They are ranked by how cleanly they come out, mainly the quiet on both sides.

- **F3** How many are proposed depends on strictness, per speaker and episode, which the person's
  answers adjust during the pass. A decided cut is never changed by this (see D4). A show's next
  episode starts from what the last one taught, held a little less firmly. The person can set a
  line for each kind of cut, and what scores at or above it is accepted without being heard. That is
  a rule and no answer: another line changes it at once, the person's own answers win, and
  nothing is learned from it. Scores keep still while there is a line, until the person has them
  brought up to date. The app suggests the lowest line above which, with 95% confidence, no more than a
  share of the person's choice is wrong, going only by cuts they heard. It never sets one by itself.

- **F4** A change made to most accepted cuts, always the same way, is offered as the setting that
  would have made it.

### Sounds that nobody needs

- **N1** A sound that someone makes while they say nothing, like a creak of their chair, is found on
  their own track. It has to be well away from any word of theirs, or it is a breath or the end of a
  word. What rises and falls with someone else's voice is that voice in the wrong microphone, and is
  left alone.
- **N2** It goes from that track only, with the quiet around it: up to where the track falls silent
  anyway, up to the next thing that speaker says, or 2 s. No time is taken out, and in a session it is
  a real gap between clips.
- **N3** How likely it is to go is learned from the answers, for all speakers and each of them: by how
  long, loud, sudden and high it is, how far from a word, and how much like a voice. A laugh or a
  "mm-hm" sounds like a voice, so it scores low until the person says otherwise, and what scores very
  low is not asked about. What is learned here says nothing about cuts, nor the other way round.
- **N4** A silence never stands in the way of a cut. Where the two meet on a track they become one:
  what either takes away is gone, and everyone stays in step.
- **N5** Sounds have a tab of their own. One is played at a time, from its own track, with the other
  speakers only if they are switched on, and the question is whether to keep it. The line from which they
  go by themselves starts at none, as for cuts (F3).
- **N6** What the session leaves out already is not asked about. It is counted, and kept apart from the
  person's own answers, as it may be gone only for being quiet.

### Longer parts

- **L1** Chatter before and after the show is told apart by how a show opens and closes: by common
  phrases, and by how its own earlier episodes did.

- **L2** What is said again soon after in the same words is an earlier take, if most of it comes
  again. Sentences that only start alike are not, nor is a whole one followed by less of itself. One
  that somebody says while someone else is talking stays, as a cut would take both.

- **L3** Talk about the recording is found by what people say about it, from pause to pause. One
  remark that could be about anything is not enough, and two close together are. Where somebody then
  takes up again what they were saying, it goes from the first time they said it to the second, and
  that is the surest sign.

- **L4** Each longer part stays in until the person says otherwise. It can be cut, or cut and saved
  as an outtake. They come up one at a time like the cuts, and play as recorded and then without
  the part; of a long one, its start and its end. Its edges are dragged on the tracks or through the
  words. It is faded like any other cut, never shorter
  than the style's shortest fade even where there is no pause. The person can also say where the show starts
  and ends.

- **L5** Small cuts inside a part that goes no longer count and are not asked about. They come back
  with the part.

- **L6** A language model of the person's own choice can look for more. It is asked only when they
  say so, and is sent words, never sound.

- **L7** The whole transcript is there to be edited like a document. It has a cursor; words are
  selected with the mouse or the keys; Backspace and Delete cut the word beside the cursor or what is
  selected, and a right click offers the rest. What goes is struck out, accepted ums too, and what is
  only suggested is tinted. The cursor moves past what it cut. A cut takes the words that were picked
  and no others: without a pause beside them, its edge is where it is quietest between two words.
  Words right beside a cut join it, and putting some back can leave a cut on either side.

- **L8** What is said is laid out by turns, not word by word. Where people talk at the same time, each
  has a line, lined up in time under the one whose turn it is, for as long as it lasts. As a cut
  takes that time from everyone, what others say meanwhile is selected along with it.

- **L9** The transcript is listened to as it is cut, from where the cursor was put or else from where
  it stopped. Moving the cursor, selecting and cutting do not stop it. It plays at normal speed until
  the person picks another, from 0.5x to 5x, which keeps the pitch, and never faster than normal
  around a cut. One key goes to the earliest part that was not heard, and then to the next. A cut
  that nobody answered or heard plays as recorded first, then as cut; it is marked on the tracks,
  announced a few seconds ahead, and named while it plays. Cuts within the listening distance of
  each other, up to four, are one before and one after. It counts as heard only once it was heard as
  cut: left before that, it starts over. What was heard is remembered beside the project, not in it,
  so undo leaves it alone; it is shown, and can be marked by hand.

- **L10** The tracks hold still while the playhead crosses them, and turn a page at the edge. Every cut
  is where it falls on each track, and any edge can be dragged there. The tracks and the text go
  together: the stretch on the tracks is shaded in the text and in view there, and what is pointed at
  or selected in one shows in the other. Either can be moved away by hand until it is sent back.

- **L11** A marker can be left at any moment, not only at a cut. A click on the tracks puts it on that
  very spot and that person's track, also where nobody speaks, and it can be dragged from there. The
  note of the last one before the playhead can be written while it plays on, and so can the note for
  the next one. What is being written stays with its marker, whatever others are passed meanwhile.

- **L12** Cutting something never brings back what was cut before. A small cut that a new one runs into
  goes with it, as only one of the two can be made there. Putting words back leaves what is beside them
  as it was. Where an earlier version lost a small cut like this, it is listed to listen to, cut again
  or leave in: it cannot be told from one that was put back by hand, so nothing is done unasked.

- **L13** What playback does by itself is said when it first happens: a cut that is played as recorded
  and then as cut, close cuts played as one, the drop to 1x, a pair that starts over. Such a tip never
  stops the sound or takes the keys. It is shown once, and the settings can bring all of them back.

### The fast pass

- **P1** For each proposed cut: play a little around it (length is a setting) as recorded, then as
  cut, then take accept or reject. The order is a setting.
- **P2** Cut-out, cut-in and the length of each fade (T9) can always be dragged on the waveform. There is no adjust
  mode to enter.
- **P3** The gap as recorded and as cut is measured out on the two waveforms. This can be turned off.
- **P5** Cuts so close that one is heard while another is played are one unit: heard together, with
  every other accepted cut near them made too, and answered together. Each can still be moved or
  left out by itself, and accepting then takes the ones that are not left out.
- **P4** The fast pass is one way of using the tool, not the only one.

## Waiting on a person

Built as settings or behind a small interface, so an answer changes a value rather than a design.

| Open                                          | Now                             | Settled by                 |
| --------------------------------------------- | ------------------------------- | -------------------------- |
| Default fade style                            | Measured from finished sessions | Listening to the test edit |
| Default pause curve                           | Measured from finished sessions | Listening to the test edit |
| Whether ums pressed against a word are hidden | A setting                       | The first real fast pass   |
| How well longer parts are found               | By phrases and repeated words   | Trying it on real episodes |
| The app's name                                | "Podcast Editor"                | A choice                   |

## Shape

A Rust workspace of its own, beside Castcorder's. `editor-core` holds every rule above in pure
code: no disk, audio, network or clock. The other crates are adapters around it, as in
[ADR 0003](../../docs/adr/0003-core-behind-ports-tested-reality-first.md).

| Crate            | Job                                                                    |
| ---------------- | ---------------------------------------------------------------------- |
| `editor-core`    | Cuts, timeline, suggestions, decisions, style                          |
| `editor-find`    | Turns ums and long pauses into cuts worth proposing                    |
| `editor-words`   | Has Whisper write down what is said, ums included                      |
| `editor-audio`   | Reads WAV and FLAC, writes edited tracks                               |
| `editor-sesx`    | Reads an Audition session, writes a cut copy ([format notes](sesx.md)) |
| `editor-project` | One episode from opening to handoff, and what is remembered            |
| `editor-ui`      | The page, and what answers its requests                                |
| `editor-app`     | The desktop window around it, and the installers                       |
| `editor-cli`     | Runs the finding and cutting from a plan file, for trials              |

The page is plain HTML and JavaScript with no build step. The app answers its requests inside the
window, so nothing listens on the network. The tests answer them over HTTP, so that a browser can
drive the same page.
