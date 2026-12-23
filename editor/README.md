# Podcast editor (experimental, unnamed)

A separate app from Castcorder, in the same repository so the two can share code and automation.
Castcorder records; this prepares the recording for editing. It proposes tightening cuts, lets you
check each by ear, and hands a cut copy to your audio editor.

There is no app yet, only a tested core. It lives on the `editor` branch until a first version is
ready, then reaches `main` as one squashed commit.

- [docs/spec.md](docs/spec.md): what is settled, with numbered rules the tests name
- [CONTEXT.md](CONTEXT.md): vocabulary, on top of Castcorder's

## Working on it

- `task editor:check` must pass.
- It is its own Cargo workspace. It may depend on Castcorder's crates by path; Castcorder never
  depends on it. A change to code Castcorder also uses goes to `main` in a pull request of its own.
- Bring `main` in by merging it.
- Everything pushed is public for good, squash or not. No show audio, transcripts, details about
  the people on a show, or anything learned from them. Test audio is made up.
