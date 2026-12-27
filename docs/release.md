# Releasing Castcorder

A release is a `vX.Y.Z` tag on `main`. It ships the desktop installers, the browser client at
`/v/X.Y.Z/` for as long as that version is supported (ADR 0002), and, once the signing key
exists, a signed updater manifest. The decisions behind this are in
[ADR 0006](adr/0006-releases-one-version-tagged-from-main.md).

## Every day

- Add a line under `## [Unreleased]` in [CHANGELOG.md](../CHANGELOG.md) for any change a
  host or guest would notice, under `### Added`, `### Changed`, `### Fixed` or `### Removed`.
- Never edit the version by hand. It lives in `castcorder/Cargo.toml`
  (`[workspace.package] version`); `task release:check` (run by CI) fails if any copy of it
  disagrees.
- Protocol changes: append new variants and fields, and append a sample of each new
  variant to `client_samples` or `core_samples` in `castcorder-protocol`, then
  `task protocol:golden`. If a line of `wire.golden` that existed at the last release has to
  change, bump `PROTOCOL_VERSION` too; otherwise `task release:protocol` (CI) fails.

## Steps

1. **Prepare.** On a branch from an up-to-date `main`:

   ```
   task release:prepare VERSION=X.Y.Z
   ```

   It refuses a version that is not newer, or an empty `[Unreleased]`. It writes the
   version to `castcorder/Cargo.toml`, `tauri.conf.json`, the Worker's manifest, both
   lockfiles and `docker-compose.yml`, and moves the `[Unreleased]` entries under
   `## [X.Y.Z] - <today>`. Review `git diff` and the entry (`task release:notes`), then run
   `task check`.

2. **Pull request.** Commit (`Release X.Y.Z`), push, and open a pull request. CI checks it
   like any other, plus the version copies, the changelog and the protocol.

3. **Merge** it into `main`. The deploy that follows serves `main`'s client at `/v/X.Y.Z/`
   until the release is published; nothing links there yet.

4. **Tag** the merge commit and push the tag:

   ```
   git fetch origin
   git tag -a vX.Y.Z origin/main -m "Castcorder X.Y.Z"
   git push origin vX.Y.Z
   ```

5. **Verify.** The Release workflow's `verify` job fails within a minute if the tag does
   not name the workspace version, a copy disagrees, the changelog has no entry, the
   commit is not on `main`, or a wire encoding of the previous release changed without a
   `PROTOCOL_VERSION` bump. Then it builds and smoke-tests the installers on Windows, macOS
   and Linux, builds `castcorder-client-X.Y.Z.tar.gz`, and creates a **draft** release
   whose notes are the changelog entry. Check the draft: every installer is attached (and a
   `-full` one per system, with the speech models inside), the
   client archive is there, and (with the updater on) `latest.json` and the `.sig` files.
   Install one if in doubt. For a first release, run the
   [v1 manual test checklist](v1-manual-test.md) against the draft's installers.

6. **Publish** the draft. That starts the Publish workflow, which runs the Deploy
   workflow on `main`: it stages every published release's client and deploys, and its
   smoke check covers `/v/X.Y.Z/`. Confirm the run is green; `task deploy:check -- X.Y.Z`
   checks the live Worker by hand. Installed apps see the new `latest.json` from now on.

A failed release: delete the tag (`git push origin :refs/tags/vX.Y.Z`) and the draft, fix on
`main`, and tag again. Once a release is published, never reuse its number: its call links
are out there. Release a new patch version instead.

## Beta track

Nightly betas (ADR 0007) let fixes reach the people who opt in without a release.

- **When.** beta.yml runs every night at 09:23 UTC and builds when `main` changed since the
  last beta (and `main` is not a release commit). To build one now: Actions, Beta, Run
  workflow (tick `force` to build even with no change).
- **What.** `X.Y.Z-beta.<YYYYMMDDHHMM UTC>`, where `X.Y.Z` is the workspace version with its
  patch number plus one (`task release:prepare` is not involved; the version is written into
  the CI checkout only). release.yml builds and smoke-tests it like a release, but Windows
  gets only the setup.exe (no .msi). beta.yml publishes it as a GitHub pre-release with its
  own `latest.json`, deletes betas a release has passed (keeping the newest 14), and starts
  the deploy, which serves its client at `/v/<version>/` and its manifest at
  `/updates/beta.json`.
- **Who gets it.** Only apps with Settings > Updates > Beta updates on (not MSI installs).
  They take the newer of the stable and the beta update, so a release that passes their beta
  reaches them too. Everyone else sees only published releases.
- **Changelog.** A beta's notes are `[Unreleased]`, so keep it current as you merge.

### Releasing a beta's code (promotion)

A release should ship code that was tested as a beta:

1. Pick the beta to release (installed and tried, or a few days on beta without trouble).
   Merge nothing else into `main` until step 3.
2. Prepare, merge and tag the release as in "Steps" above. The release pull request changes
   only the version copies and the changelog.
3. release.yml's verify job prints `promotion: this release ships the code of v...-beta...`.
   If it warns instead, other files changed since the newest beta: either build a beta of
   this commit (Run workflow) and test it, or release anyway knowingly.

## One-time setup: updater signing (human only)

Until this is done, releases build without updater artifacts and `verify` prints a notice.
The private key must never enter the repository.

1. Generate a key pair on your own machine, with a password:

   ```
   cargo tauri signer generate -w ~/.tauri/castcorder.key
   ```

   This writes the private key to `~/.tauri/castcorder.key` and the public key to
   `~/.tauri/castcorder.key.pub`. Back both up and the password with them: losing the key
   means installed apps can never take another update.

2. Add the secrets and the variable to the repository (Settings, Secrets and variables,
   Actions), or with `gh`:

   ```
   gh secret set TAURI_SIGNING_PRIVATE_KEY < ~/.tauri/castcorder.key
   gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD
   gh variable set TAURI_UPDATER_PUBKEY < ~/.tauri/castcorder.key.pub
   ```

3. The next release signs the NSIS and MSI installers, the macOS `.app.tar.gz` and the
   AppImage, and attaches `latest.json` (windows-x86_64, windows-x86_64-nsis,
   windows-x86_64-msi, darwin-x86_64, darwin-aarch64, linux-x86_64). On Windows an app
   updates from the installer it was installed with: a setup.exe install silently, with
   no window, then starts the new version; an MSI install through msiexec's progress bar
   (it is per machine, so Windows asks to elevate). Tauri's updater reads it from
   `https://github.com/scnerd/castcorder/releases/latest/download/latest.json`.

4. The app side is done (cast-qci, cast-b3k): signed builds carry the public key and
   endpoint (the release workflow's overlay config). The app looks for a newer signed
   release at start and every 6 hours and downloads it in the background. Once it is
   downloaded, the home shows "Castcorder X is ready" with Restart to update, and the tray
   item reads "Restart to update to Castcorder X". Either one installs it and restarts,
   but both are refused while a call is on. Quit installs a downloaded update too. With
   nothing downloaded, the tray item checks now, and so does Settings, Updates, "Check
   for updates" (which also offers Restart to update once one is downloaded). Unsigned and development builds have no
   updates. Installed apps only update once a release containing the updater has been
   installed, so on the first signed release, check that the next release reaches it.

## Updates

Automatic updates are on by default; Settings, Updates turns them off (saved as
`auto-update` in the app's data folder, beside `update-track`; `castcorder-app` `autoupdate`).

- **On.** The app checks at start and every 6 hours (on its update track: betas only if
  Beta updates is on) and downloads in the background. A downloaded update installs by
  itself once the app has been quiet for 10 minutes without a break: the host is running,
  no guest is in a call hosted here and no take records, the host machine's microphone is
  not in a call, no guest's recordings are still syncing to this library, the call window
  is not on screen and does not say it is in a call or still sending recordings (its page
  reports that through the `call_busy` command), and the app's own window is in the tray
  or minimized. It checks every 30 seconds, and again with the home's own rule just before
  installing. The app then restarts into the tray (a `start-hidden-once` marker, honoured
  for 10 minutes). Until then the home and tray offer Restart to update, and Quit installs.
- **Off.** No checks in the background; "Check for updates" (in the tray menu or in
  Settings, Updates) still checks and downloads, and that update installs on Restart to
  update or on Quit.

## Reference

| Task                            | What it does                                                         |
| ------------------------------- | -------------------------------------------------------------------- |
| `task release:prepare VERSION=` | Bump every copy of the version, move the changelog entries           |
| `task release:check [TAG=v...]` | Every copy agrees, the changelog is well formed (and has the tag's)  |
| `task release:notes [VERSION=]` | Print the changelog entry (the release notes)                        |
| `task release:protocol [BASE=]` | `wire.golden` keeps the last release's lines, or the version went up |
| `task protocol:golden`          | Rewrite `wire.golden` from the protocol test samples                 |
| `task release:test`             | The release tooling's tests (the beta track)                         |

| Workflow            | When                       | What                                                      |
| ------------------- | -------------------------- | --------------------------------------------------------- |
| `ci.yml`            | pull requests, `main`      | `release:check` and `release:protocol` in the hygiene job |
| `release.yml`       | a `v*` tag (or by hand)    | verify, installers, client archive, draft release         |
| `beta.yml`          | nightly, or by hand        | a beta: build (release.yml), pre-release, deploy          |
| `publish.yml`       | a release is published     | starts `deploy.yml` on `main`                             |
| `deploy.yml`        | `main`, or started by hand | serves every published client and `main`'s, deploys       |
| `speech-models.yml` | by hand, once per set      | publishes the speech models the app downloads             |

The release `speech-models-1` holds the speech models that installed apps download. Never delete
it or change its files. New files get a new tag (speech-models.yml) and a new address in
`castcorder-host`'s `speech.rs`.
