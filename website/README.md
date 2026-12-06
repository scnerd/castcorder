# website

The public website, <https://castcorder.diecastmediagroup.com>: one Hugo page (what Castcorder
is, how it works, downloads, FAQ) and a 404. It is hosted like the DieCast Media Group site:
Cloudflare Pages builds it from the repository with Hugo, with no workflow of ours involved.
It is separate from the Worker (`castcorder/worker`), which serves the browser client and the
rendezvous at `castcorder.jexmax.workers.dev`.

## Working on it

Needs Hugo extended 0.171 or newer.

```
cd website
hugo server          # http://localhost:1313, reloads on save
hugo --gc --minify   # what Cloudflare Pages runs; output in public/
```

- Page: `layouts/index.html`. Shell, nav and footer: `layouts/_default/baseof.html`,
  `layouts/partials/`. Styles: `assets/css/site.css`. Links and text used in several places:
  `[params]` in `hugo.toml`.
- Download links: `assets/js/download.js` asks the GitHub API for the latest published release
  and points each button at its installer (names carry the version), highlighting the visitor's
  system. Without JavaScript, or when the API is unreachable, every button links to the
  releases page. So a release needs no change here, unless the installer names change: then
  update `PATTERNS` in that file.
- Write ASCII only (the `ascii-only` hook); use HTML entities such as `&middot;` in templates.
- Copy follows the [CHANGELOG](../CHANGELOG.md) and [CONTEXT.md](../CONTEXT.md). Check a new
  claim against them before adding it.

## Hosting: one-time setup (human only)

In the Cloudflare dashboard of the account that holds the `diecastmediagroup.com` zone:

1. **Workers & Pages** > **Create** > **Pages** > **Connect to Git**. Choose GitHub and the
   `scnerd/castcorder` repository (install or extend the Cloudflare Pages GitHub app to it if
   asked).
2. Project name `castcorder-site`, production branch `main`, framework preset **Hugo**:
   - Build command: `hugo --gc --minify`
   - Build output directory: `public`
   - Root directory (advanced): `website`
   - Environment variable: `HUGO_VERSION` = `0.171.1` (the version it was built and checked with)
3. After the project exists, **Settings** > **Build** > **Build watch paths**: include
   `website/*` only. Without this every push to `main` (several a day) starts a build, and the
   free plan has 500 a month. Set **Preview branch** to **None** (or to custom branches only)
   for the same reason.
4. **Custom domains** > **Set up a custom domain** > `castcorder.diecastmediagroup.com`. If the
   zone is in the same account, Pages adds the CNAME itself. If not, add a proxied `CNAME`
   record `castcorder` -> `castcorder-site.pages.dev` in the zone's DNS, then finish the step.
5. Check: <https://castcorder.diecastmediagroup.com> loads, and "Download for ..." points at the
   latest release's installer.
