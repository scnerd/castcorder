# Beta track: nightly pre-releases, opt in, releases promote a beta

ADR 0006 made every release a strict `X.Y.Z` tag from `main`, published by hand. That keeps
releases stable but slow: a fix reaches nobody until someone prepares, tags and publishes a
release. The beta track lets fixes reach the people who ask for them within a day, without
loosening the stable track. The steps are in [docs/release.md](../release.md), "Beta track".

- **Nightly when `main` changed, and on demand.** beta.yml runs every night and builds only
  when `main` moved since the last beta (and is not itself a release commit); "Run workflow"
  builds one now (`force` builds even with no change). A build per commit would spend an hour
  of three-platform CI on every merge.
- **Version `X.Y.Z-beta.<YYYYMMDDHHMM>`, `X.Y.Z` the next patch.** Semver orders it after the
  release `main` carries and before the next one (`0.1.3 < 0.1.4-beta.N < 0.1.4`), which is
  what Tauri's updater compares. The stamp is UTC, so two betas of one day still sort. This
  replaces ADR 0006's "no pre-release labels" for betas only; releases stay strict.
- **Written into the build, never committed.** `release.py set-version` writes the beta's
  version to every copy in the CI checkout, so the installers, the client archive and the
  call links all agree, and `main` keeps its release version.
- **No .msi.** The MSI bundler takes no `-beta` label. An MSI install never offers betas: the
  beta manifest's Windows entry is the setup.exe, which would uninstall the MSI install first
  and make Windows ask to confirm.
- **Published by CI as a GitHub pre-release.** No human tags or publishes a beta. GitHub's
  `releases/latest` skips pre-releases, so the stable manifest never names one. A release
  made with `GITHUB_TOKEN` starts no other workflow, so beta.yml starts the deploy itself, and
  release.yml ignores `v*-beta.*` tags in any case.
- **Its own manifest, served by the Worker.** The deploy stages each published beta's client
  at `/v/<version>/` (ADR 0002, like a release's) and the newest beta's `latest.json` at
  `/updates/beta.json`. Every signed build carries that URL as `plugins.updater.betaEndpoints`.
- **Opt in, and the newer of both tracks.** Settings > Updates > Beta updates (off by default,
  saved in the app's data folder). With it on, the app reads both manifests and takes the
  newer update, so beta users move onto a release as soon as it passes their beta. Turning it
  off keeps the current beta until a release passes it; the app never downgrades.
- **Old betas go only once a release passed them.** The newest 14 are always kept; an older
  beta's release, tag and served client are deleted only when its version is below the
  newest release, since every app on it, betas on or off, takes that release.
- **A release promotes a beta.** release.yml's verify job finds the newest beta in the tag's
  history and warns when anything other than the release files (version copies, changelog)
  changed since. Then the release ships exactly the code that was tested as that beta,
  rebuilt with its own version. A warning, not a failure, until the track has run for a while.

## Considered options

- **A beta per commit on `main`.** Fastest, but each build is about an hour of Windows, macOS
  and Linux runners, and most merges land in batches.
- **Publish the beta's exact binaries as the release.** True promotion of the bits, but the
  binaries carry the beta's version, which the call links, the updater and the About text all
  show. Rebuilding the same commit with the release version is the next best thing.
- **The beta manifest on a rolling GitHub release.** No Worker involvement, but a moving tag
  and a permanent pseudo-release on the releases page, which stage-releases.sh would also have
  to skip.
- **Per-channel `endpoints` only (one manifest per track).** Tauri reads the first endpoint
  that answers, not the newest, so a beta user would never be offered a release that passed
  their beta until the next beta was built.

## Consequences

- Betas need the updater signing key; beta.yml fails without it.
- Each beta adds a client to the Worker's static assets until a release passes it; the asset
  limit check in deploy.yml still applies.
- Stable apps built before this change have no `betaEndpoints`: the toggle appears once a
  build with it is installed.
