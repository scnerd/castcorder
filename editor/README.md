# Podcast editor (experimental, unnamed)

A desktop app for the first pass over a recorded podcast. It finds ums, long pauses, retakes and
chatter around the show, plays each cut before and after, and writes a cut copy to go on editing in
Audition or Audacity. Your recordings and sessions are never changed.

- Opens an Audition session, or the recordings themselves (WAV or FLAC, one per person).
- Every cut is yours: drag its edges, accept, reject, or leave a marker for later.
- Everything runs on your computer, the speech recognition too. It wants a graphics card; without
  one, expect listening to take hours.
- What you answer adjusts the rest of the episode, and the show's next one.

It is a separate app from Castcorder, in the same repository so the two can share code and
automation. Castcorder records; this prepares the recording for editing.

- [docs/spec.md](docs/spec.md): what is settled, with numbered rules the tests name
- [CONTEXT.md](CONTEXT.md): vocabulary, on top of Castcorder's

## Working on it

- `task editor:check` must pass, and `task editor:page` drives the app's page in a browser.
- `task editor:app` runs the app. `task editor:model` fetches the speech model for it (570 MB).
- Installers are built for every pull request that touches the editor, as artifacts of the "Editor
  installers" workflow. They are not signed. An editor release must never be the repository's
  latest one: Castcorder's updater reads that.
- It is its own Cargo workspace. It may depend on Castcorder's crates by path; Castcorder never
  depends on it. A change to code Castcorder also uses goes to `main` in a pull request of its own.
- Bring `main` in by merging it.
- Everything pushed is public for good, squash or not. No show audio, transcripts, details about
  the people on a show, or anything learned from them. Test audio is made up.
