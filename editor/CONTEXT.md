# Context

Turns a finished Castcorder recording into a proposed podcast edit that a human checks, then finishes in an audio editor.
Terms from Castcorder's [CONTEXT.md](../CONTEXT.md) (Call, Take, Track, Aligned Track, Participant) keep their meaning here.

## Language

**Editor**: The person editing the episode. _Avoid_: user
**Audio editor**: The program the episode is finished in (Audition, Audacity). _Avoid_: DAW, editor (alone)
**Suggestion**: A proposed cut: where, why, how sure, and its decision (open, accepted, rejected). It never changes a recording. _Avoid_: detection
**Handoff**: Writing the current edit out for an audio editor, always as new files. _Avoid_: export, sync
**Look Back**: Reading a finished session to learn how it differs from the handoff. It never changes the session. _Avoid_: import, round trip
**Edit Copy**: A cleaned-up copy of an aligned track, the same length, that handoffs use in its place. The original is still what detection hears. _Avoid_: processed track, master
**Episode**: The files an editor brought together to become one published piece, placed on one timeline. One call can feed several episodes, and one episode can use several calls. _Avoid_: call, take, project
**Ripple Cut**: Removing a span of time and moving everything after it earlier by the same amount, on every track. _Avoid_: rolling cut (in audio and video editors a roll moves the join between two clips and changes no lengths)
**Tightening**: Removing ums, dead air and false starts without changing what is said. _Avoid_: cleanup (that is sound repair, done in the audio editor)
**Confidence**: How sure the app is that a suggestion is what it claims to be (this is an um). _Avoid_: score (alone)
**Cleanliness**: How likely the join is to be inaudible if the suggestion is accepted. A certain um can still make a bad cut. _Avoid_: quality
**Pause Curve**: The setting that maps each pause's length to its new length. _Avoid_: silence threshold
**Gap**: The time from the end of what is said before a cut to the start of what is said after it, by anyone. Ums, breaths and silence are part of it. _Avoid_: silence, pause (a gap may have an um in it)
**Pause**: A gap long enough to notice, whatever is in it. _Avoid_: silence, dead air
**Distraction**: How much an um stands out to a listener, driven mainly by how often that person has been saying it nearby. Separate from Confidence and Cleanliness. _Avoid_: severity
**Show Style**: The settings that make a show sound like itself: how readily ums, breaths and pauses are cut, and how joins are crossfaded. Belongs to a show, never global. _Avoid_: preset, profile
**Fast Pass**: Going through proposed cuts one after another, hearing a second or two around each, before then after, and deciding. The full listen-through happens in the audio editor. _Avoid_: review, listen-through
**Marker**: A flag on a proposed cut, carried into the audio editor so the person can come back to that spot. Independent of the decision: an accepted, rejected or open cut can each have one. _Avoid_: label, bookmark
**Double Cut**: Two cuts around something kept, such as shortening the space on both sides of a breath. Not proposed by the app for now; leave a Marker. _Avoid_: split cut
**Longer Part**: A passage that may not belong in the episode: chatter before or after the show, an earlier take, production talk. Found by what is said, and looked at before the fast pass. _Avoid_: section, segment
**Outtake**: A longer part that is cut and also written out by itself. _Avoid_: blooper, clip
