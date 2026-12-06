/* Castcorder website: fill the download links from the latest GitHub release.
   Installer names carry the version, so the page asks the GitHub API for the latest
   release and points each button at its exact file. Without JavaScript, or if the API
   cannot be reached, every link stays on the releases page, which always works. */
(function () {
  'use strict';

  var API = 'https://api.github.com/repos/scnerd/castcorder/releases/latest';
  var CACHE_KEY = 'castcorder-latest-v1';
  var CACHE_MS = 30 * 60 * 1000;

  // Which release asset each data-asset slot gets.
  var PATTERNS = {
    'windows': /_x64-setup\.exe$/,
    'windows-msi': /_x64_en-US\.msi$/,
    'mac': /_universal\.dmg$/,
    'linux': /_amd64\.AppImage$/,
    'linux-deb': /_amd64\.deb$/
  };
  var LABELS = { windows: 'Windows', mac: 'macOS', linux: 'Linux' };

  function detectOs() {
    var p = ((navigator.userAgentData && navigator.userAgentData.platform) ||
      navigator.platform || '') + ' ' + navigator.userAgent;
    if (/Android|iPhone|iPad|iPod/i.test(p)) return 'mobile';
    if (/Win/i.test(p)) return 'windows';
    if (/Mac/i.test(p)) return 'mac';
    if (/Linux|X11|CrOS/i.test(p)) return 'linux';
    return null;
  }

  function cached() {
    try {
      var raw = sessionStorage.getItem(CACHE_KEY);
      if (!raw) return null;
      var c = JSON.parse(raw);
      return Date.now() - c.at < CACHE_MS ? c.release : null;
    } catch (e) { return null; }
  }

  function remember(release) {
    try { sessionStorage.setItem(CACHE_KEY, JSON.stringify({ at: Date.now(), release: release })); } catch (e) { /* private mode */ }
  }

  function fetchLatest() {
    var hit = cached();
    if (hit) return Promise.resolve(hit);
    return fetch(API, { headers: { 'Accept': 'application/vnd.github+json' } })
      .then(function (r) { if (!r.ok) throw new Error('HTTP ' + r.status); return r.json(); })
      .then(function (j) {
        var release = {
          tag: j.tag_name,
          assets: (j.assets || []).map(function (a) { return { name: a.name, url: a.browser_download_url }; })
        };
        remember(release);
        return release;
      });
  }

  function findAsset(release, slot) {
    var re = PATTERNS[slot];
    for (var i = 0; i < release.assets.length; i++) {
      if (re.test(release.assets[i].name)) return release.assets[i];
    }
    return null;
  }

  function apply(release, os) {
    document.querySelectorAll('[data-asset]').forEach(function (a) {
      var asset = findAsset(release, a.getAttribute('data-asset'));
      if (asset) { a.href = asset.url; }
    });
    document.querySelectorAll('[data-dl-version]').forEach(function (el) {
      el.textContent = release.tag;
    });
    var primary = document.querySelector('[data-dl-primary]');
    if (primary && LABELS[os]) {
      var asset = findAsset(release, os);
      if (asset) {
        primary.href = asset.url;
        primary.textContent = 'Download for ' + LABELS[os];
        var note = document.querySelector('[data-dl-note]');
        if (note) note.textContent = release.tag + ' for ' + LABELS[os] + '. Other systems are under Download. Guests need no download.';
      }
    }
  }

  function init() {
    var os = detectOs();
    var card = os && document.querySelector('.os[data-os="' + os + '"]');
    if (card) card.classList.add('is-yours');
    if (os === 'mobile') {
      var primary = document.querySelector('[data-dl-primary]');
      if (primary) { primary.href = '#download'; primary.textContent = 'Get it for your computer'; }
      var note = document.querySelector('[data-dl-note]');
      if (note) note.textContent = 'The app runs on Windows, macOS and Linux. Guests join from a browser; nothing to install.';
    }
    if (!window.fetch || !document.querySelectorAll) return;
    fetchLatest().then(function (r) { apply(r, os); }).catch(function () { /* links stay on the releases page */ });
  }

  if (document.readyState !== 'loading') init();
  else document.addEventListener('DOMContentLoaded', init);
})();
