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
- **D6** Only proposed cuts can be edited. There is no way to draw a new one.

### Cuts and time

- **T1** A cut is a cut-out, a cut-in and a fade length, in samples. The fade is centred on both
  edges, so changing its length never changes the episode's length.
- **T2** A cut removes the same time from every track. Clips keep their relative alignment.
- **T3** Speech is sliced. Music moves with the timeline and is never sliced; a music clip that
  spans a cut stays whole and keeps its start.
- **T4** Outside the fades, every kept sample is identical to the source.
- **T5** All exported tracks of one episode have equal length.

### Joins

- **J1** Joins are crossfaded. How long, how close to the next word and how much pause to leave are
  show style, never fixed in code. Where one side of a cut has less recording than the fade needs,
  that track gets a shorter fade; nothing stops short at full level. Where clips on a
  track already lay on top of each other, the longest one sets the fade and the others keep the
  edges they had.
- **J2** A proposed fade does not cross a known audible breath. A breath is kept whole or removed
  whole. The faint end of the um itself is not a breath.
- **J3** If there is no room for a fade the style allows, the cut is not proposed. Neither is one that would
  collide with a cleaner one. Every um left alone says why.

### In and out

- **I1** An Audition session goes in and a cut copy comes out. Everything the cuts do not touch is
  preserved. The original session is never written to.
- **I2** Loose audio files go in and edited tracks come out, one per input track, so the tool is
  useful without Audition.
- **I3** Handoffs are always new files. An existing file is never overwritten.

### Finding ums

- **F1** Ums are found by Whisper, prompted to keep them.
- **F2** They are ranked by how cleanly they come out, mainly the quiet on both sides.
- **F3** How many are proposed depends on strictness, per speaker and episode, which the person's
  answers adjust during the pass. A decided cut is never changed by this (see D4).

### The fast pass

- **P1** For each proposed cut: play a little around it (length is a setting) as recorded, then as
  cut, then take accept or reject. The order is a setting.
- **P2** Cut-out, cut-in and fade length can always be dragged on the waveform. There is no adjust
  mode to enter.

## Waiting on a person

Built as settings or behind a small interface, so an answer changes a value rather than a design.

| Open                                          | Now                                   | Settled by                            |
| --------------------------------------------- | ------------------------------------- | ------------------------------------- |
| Default fade style                            | Measured from finished sessions       | Listening to the test edit            |
| Whether Audition loads a cut session cleanly  | Checked by reading the file back only | Opening the test edit                 |
| Whether ums pressed against a word are hidden | A setting                             | The first real fast pass              |
| An um while someone else is talking           | Not proposed                          | Later: silence that one track instead |
| False starts                                  | Not found yet                         | A reliable way to tell them apart     |

## Shape

A Rust workspace of its own, beside Castcorder's. `editor-core` holds every rule above in pure
code: no disk, audio, network or clock. The other crates are adapters around it, as in
[ADR 0003](../../docs/adr/0003-core-behind-ports-tested-reality-first.md).

| Crate          | Job                                                                    |
| -------------- | ---------------------------------------------------------------------- |
| `editor-core`  | Cuts, timeline, suggestions, decisions, style                          |
| `editor-find`  | Turns ums in a transcript into cuts worth proposing                    |
| `editor-words` | Has Whisper write down what is said, ums included                      |
| `editor-audio` | Reads WAV and FLAC, writes edited tracks                               |
| `editor-sesx`  | Reads an Audition session, writes a cut copy ([format notes](sesx.md)) |
| `editor-cli`   | Runs the above from a plan file, until there is an app                 |

The app has no name yet.
