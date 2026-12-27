// The editor: one view of the episode with tabs for its transcript with the longer parts, its cuts and writing it.
// They can be gone through in any order, and whatever was answered can be changed on any of them.
import { ask, attempt, button, change, el, episode, say, show, state } from "/app.js";
import { tip } from "/tips.js";
import { clock, drawOver, overAt } from "/draw.js";
import * as parts from "/parts.js";
import * as pass from "/pass.js";
import { tabOf } from "/pass.js";
import { stateOf } from "/scores.js";
import { panel } from "/tune.js";
import * as write from "/write.js";

// Where the page is as high as the window, and never scrolls. As in app.css.
export const FIT = "(min-width: 1000px) and (min-height: 600px)";

const TABS = { parts: "Transcript", cuts: "Cuts", sounds: "Sounds", write: "Write the edit" };
const VIEWS = {
  parts,
  // Those are not there yet while the page loads.
  get cuts() {
    return pass.cutsTab;
  },
  get sounds() {
    return pass.soundsTab;
  },
  write,
};

let root = null; // the editor while it is on the page
let tab = null; // which tab is open, once that is known
let tuned = null; // whether the settings are shown, once that is known
let peaks = [];
let gaps = []; // where each track has nothing in the session, by track: [from, to]
export let tuner = null; // the settings beside the timeline

const $ = (id) => root?.querySelector(`#${id}`);
const project = () => state.project;

// One thing at a time, in the order it was asked for.
let line = Promise.resolve();
export const once = (work) => (line = line.then(work, work));

export const tracks = () =>
  project()
    .tracks.map((t, index) => ({ ...t, index, colour: index % 6, gaps: gaps[index] || [] }))
    .filter((t) => t.kind !== "music" && !silent(t));
// Whether nothing on a track is heard, as on one that is muted.
const silent = ({ gaps }) => gaps.length === 1 && gaps[0][0] === 0 && gaps[0][1] >= project().length - 0.01;

export const shows = (name) => Boolean(root) && tab === name;

// The frequencies on each track between two moments, by track, if they are to be shown.
export async function sounds(from, to, steps) {
  if (state.preferences.sound === "wave") return new Map();
  const all = tracks().map(async ({ index: track }) => {
    const shades = new Uint8Array(await ask("spectrum", { track, from, to, steps }));
    return [track, { from, to, shades }];
  });
  return new Map(await Promise.all(all));
}

// A button at the bottom of a tab, with the key that does the same.
export function key(id, text, hint, act, more) {
  const node = button(text, act, { id, ...more });
  node.append(el("small", {}, hint));
  return node;
}

// Does what a key stands for on the open tab, unless it is meant for what has the focus.
export function press(e, keys) {
  if (document.querySelector("dialog[open]")) return;
  const typing = e.target.matches("input:not([type=checkbox],[type=range]),select");
  const name = e.key.toLowerCase();
  // The arrows move a slider, and everything else goes on as usual: it can be moved and played.
  if (e.target.matches("input[type=range]") && name.startsWith("arrow")) return;
  if (e.ctrlKey || e.metaKey || e.altKey || typing || e.target.matches("summary")) return;
  // A button that was tabbed to does its own thing.
  if (e.target.matches("button") && (name === "enter" || name === " ") && !e.target.closest("#bar")) return;
  if (!keys[name]) return;
  e.preventDefault();
  if (!e.repeat) keys[name]();
}

// ---- what is on screen

// What there is to answer on a tab.
const on = (name) => (name === "parts" ? project().parts : project().cuts.filter((c) => tabOf(c) === name));
// The cuts that the marks along the whole episode are for.
const marked = () => on(tab === "sounds" ? "sounds" : "cuts");

// Shows everything as it is now. `autoplay` is for a cut or part that has just come up.
export function update(autoplay = false) {
  if (!root) return;
  if (!project()?.cuts) return show();
  const open = (one) => (one.choice ?? stateOf(one)) === "open";
  for (const name of Object.keys(TABS)) {
    const node = $(`tab-${name}`);
    node.setAttribute("aria-current", String(name === tab));
    const all = name === "write" ? [] : on(name);
    const waiting = all.filter(open).length;
    // Only the number where there is little room.
    const words = !all.length ? ["none"] : [String(waiting || "none"), el("i", {}, " to go")];
    node.lastElementChild.replaceChildren(...(name === "write" ? [] : words));
  }
  $("undo").disabled = !state.undo;
  follow();
  tuner.sync(state, pass.tuning());
  parts.sync();
  whole();
  return VIEWS[tab].render(autoplay);
}

// ---- the cut copy of a session

let kept = null; // what has become of it
let asking = null;
let wanted = false; // whether the person asked for it to be saved, and waits to hear of it
export const copy = () => kept;

// Asks until it is written, a moment after the last change.
export function follow() {
  clearTimeout(asking);
  if (!root || !project()?.session) return;
  asking = setTimeout(async () => {
    const now = await ask("copy").catch(() => null);
    if (!root) return;
    const changed = JSON.stringify(now) !== JSON.stringify(kept);
    if (now?.left && now.left !== kept?.left && kept) say("You changed the cut copy, so it is left alone. The next save starts a new one.");
    kept = now;
    if (wanted && now && !now.busy) {
      wanted = false;
      if (!now.error) say(now.path ? `Saved ${name(now.path)}, ${contents(now.saved)}.` : "Nothing to save yet.");
    }
    if (changed && tab === "write") write.render();
    saved();
    if (now?.busy) follow();
  }, 400);
}

const name = (path) => path.split(/[\\/]/).pop();
const many = (n, what) => `${n} ${what}${n === 1 ? "" : "s"}`;
export const contents = ({ cuts, markers }) => `with ${many(cuts, "cut")} and ${many(markers, "marker")}`;
export const when = ({ at }) => {
  const then = new Date(at * 1000);
  const time = then.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return then.toDateString() === new Date().toDateString() ? `at ${time}` : `on ${then.toLocaleDateString()} at ${time}`;
};

// Writes the cut copy now, whether or not it follows every answer.
export const save = (call = "save_copy") =>
  once(async () => {
    if (!root || !project()?.session || wanted) return;
    if (!(await attempt(() => ask(call)))) return;
    wanted = true;
    saved();
    follow();
  });

let tally = "";
function saved() {
  const { saved: last, error, current, busy, path } = kept || {};
  const all = error
    ? ""
    : path && last && current && !busy
      ? `Cut copy saved ${when(last)}.`
      : path && last && !busy && !state.preferences.follow
        ? `Cut copy out of date, saved ${when(last)}.`
        : "";
  $("tally").textContent = [tally, all].filter(Boolean).join(". ");
  const button = $("save");
  if (button) {
    button.disabled = wanted;
    button.textContent = wanted ? "Saving..." : "Save";
  }
  // It stays until a save works out, on every tab.
  const trouble = $("trouble");
  trouble.hidden = !error;
  const text = error ? `The cut copy could not be saved: ${error}. Your answers are safe.` : "";
  if ($("why").textContent !== text) $("why").textContent = text;
}

// Opens a tab, at the part or cut with this id if there is one.
export function go(name, id, autoplay = false) {
  if (id !== undefined) VIEWS[name].pick(id);
  if (name !== tab || !$("bench").firstElementChild) {
    VIEWS[tab].stop();
    tab = name;
    $("foot").replaceChildren();
    VIEWS[tab].start($("bench"), $("foot"));
    $("bench").scrollTop = 0;
    scrollTo(0, 0);
  }
  return update(autoplay);
}

// Where the open tab is in the episode, and how far along it is.
export function where(text, counted) {
  if (!root) return;
  $("where").textContent = text;
  tally = counted;
  saved();
}
export function at(seconds) {
  $("clock").hidden = seconds === null;
  if (seconds !== null) $("clock").textContent = clock(seconds);
}

function whole() {
  if (!root) return;
  const { length, parts: longer, notes } = project();
  const cuts = marked();
  const now = { cut: ["cuts", "sounds"].includes(tab) ? VIEWS[tab].place() : null, part: tab === "parts" ? parts.place() : null };
  const heard = tab === "parts" ? parts.listened() : [];
  const head = tab === "parts" ? parts.head() : null;
  const seen = tab === "parts" ? parts.seen() : null;
  drawOver($("over"), { peaks, tracks: tracks(), length, cuts, parts: longer, notes: notes.map(([t]) => t), heard, head, seen, ...now });
}
export const redrawOver = whole;

// A click on the whole episode goes to a longer part if it is on one. If not, it goes there in the
// transcript, or to the nearest cut on the other tabs. The marks along the bottom are always the cuts.
function jump(e) {
  const { length, parts: longer } = project();
  const { t, reach, marks } = overAt($("over"), e, length);
  const part = longer.find((p) => t > p.cut_out - reach && t < p.cut_in + reach);
  if (part && !marks) return go("parts", part.id, true);
  if (tab === "parts" && !marks) return parts.seek(t);
  const far = (c) => Math.abs(c.cut.cut_out - t);
  const nearest = [...marked()].sort((a, b) => far(a) - far(b))[0];
  if (nearest) go(tabOf(nearest), nearest.id, true);
}

export function settings(on) {
  tuned = on;
  tuner.node.hidden = !on;
  $("desk").classList.toggle("tuned", on);
  $("settings").setAttribute("aria-expanded", String(on));
}

// What the tracks show.
const SOUND = { both: "Both", spectrum: "Spectrogram", wave: "Waveform" };
async function look(sound) {
  const kept = await attempt(() => ask("preferences", { ...state.preferences, sound }));
  if (!kept || !root) return;
  state.preferences = kept;
  $("sound").value = kept.sound;
  VIEWS[tab].look?.();
}

// ---- undo

// Takes the last change back, and goes to where it was made so that it is seen.
const undo = () =>
  once(async () => {
    if (!root || !state.undo) return;
    (VIEWS[tab].settle || VIEWS[tab].quiet)();
    const { style, auto, ...was } = structuredClone(project());
    if (!(await change("undo")) || !root) return;
    const now = project();
    if (!now?.cuts || JSON.stringify(now.style) !== JSON.stringify(style)) return update();
    const lines = (of) => JSON.stringify([of.um.line, of.pause.line, of.noise.line, of.crossing]);
    if (lines(now.auto) !== lines(auto)) {
      const same = (a, b) => a.every((one, i) => one.decision === b[i]?.decision);
      if (same(was.cuts, now.cuts) && same(was.parts, now.parts)) return go(now.auto.noise.line !== auto.noise.line ? "sounds" : "cuts");
    }
    const said = {
      parts: (p) => JSON.stringify([p.choice, p.marker, p.cut_out, p.cut_in, p.fade, p.longer]),
      cuts: (c) => JSON.stringify([c.decision, c.marker, c.cut, c.own, c.quiet]),
    };
    for (const name of ["parts", "cuts"]) {
      const before = new Map(was[name].map((one) => [one.id, said[name](one)]));
      const back = now[name].find((one) => before.has(one.id) && before.get(one.id) !== said[name](one));
      // An edge or a fade that was dragged in the transcript is seen to go back there.
      const shaped = name === "cuts" && back && was.cuts.find((one) => one.id === back.id).decision === back.decision;
      if (shaped && VIEWS[tab].sees?.(back.cut)) return update();
      if (back) return go(name === "cuts" ? tabOf(back) : name, back.id, true);
      // One that was pointed out, or found by a language model, is gone again.
      if (name === "parts" && now.parts.length !== was.parts.length) return go("parts");
    }
    update();
  });

// ---- putting it on the page

function build() {
  // A click leaves the keys to the tab: Enter accepts a cut and does not press this again.
  const plain = (text, act, more) =>
    button(text, (e) => {
      if (e.detail) e.currentTarget.blur();
      act();
    }, { ...more, class: `b ${more?.class || ""}` });
  const tabs = Object.entries(TABS).map(([name, text]) => {
    const node = plain(text, () => go(name), { id: `tab-${name}`, class: "tab" });
    node.append(" ", el("span", {}));
    return node;
  });
  return el(
    "div",
    { id: "editor", style: "display:contents" },
    el(
      "header",
      { id: "head", class: "panel" },
      el("h1", { title: project().name }, project().name),
      el("nav", { "aria-label": "The edit" }, ...tabs),
      el(
        "div",
        { class: "row" },
        el(
          "select",
          {
            id: "sound",
            title: "What the tracks show (S)",
            "aria-label": "What the tracks show",
            onchange: (e) => {
              e.target.blur();
              look(e.target.value);
            },
          },
          ...Object.entries(SOUND).map(([value, text]) => el("option", { value, selected: value === state.preferences.sound }, text)),
        ),
        project().session
          ? plain("Save", () => save(), { id: "save", title: "Write the cut copy for Audition now (Ctrl+S)" })
          : "",
        plain("Undo", undo, { id: "undo", title: "Z" }),
        plain("Settings", () => settings(!tuned), { id: "settings", "aria-controls": "tune" }),
        plain("Close", async () => (await change("close")) && show()),
      ),
    ),
    el("canvas", {
      id: "over",
      role: "img",
      "aria-label":
        "The whole episode, with its longer parts as blocks and a mark for each cut. Click to go to one.",
      onclick: jump,
    }),
    el(
      "div",
      { id: "status" },
      el("p", { id: "clock" }),
      el("p", { id: "where" }),
      el("p", { id: "tally", "aria-live": "polite" }),
      el(
        "div",
        { id: "trouble", role: "alert", hidden: true },
        el("p", { id: "why" }),
        plain("Try again", () => save()),
        plain("Save under another name", () => go("write")),
      ),
    ),
    el("div", { id: "desk" }, el("div", { id: "bench" }), tuner.node),
    el("div", { id: "foot" }),
  );
}

addEventListener("keydown", (e) => {
  if (!root || document.querySelector("dialog[open]")) return;
  const name = e.key.toLowerCase();
  if (!["z", "s"].includes(name) || e.altKey || e.shiftKey || e.repeat) return;
  if (name === "s" && (e.ctrlKey || e.metaKey)) {
    e.preventDefault();
    return void save();
  }
  if (e.target.matches("input:not([type=checkbox],[type=range]),select")) return;
  e.preventDefault();
  if (name === "z") return void undo();
  const all = Object.keys(SOUND);
  look(all[(all.indexOf(state.preferences.sound) + 1) % all.length]);
});

// What is below the edge of a panel fades out, so that it is seen that there is more.
function fade() {
  for (const node of [$("bench"), $("side"), tuner.node])
    node?.classList.toggle("more", node.scrollHeight - node.scrollTop - node.clientHeight > 24);
}

export function redraw() {
  if (!root) return;
  whole();
  VIEWS[tab].redraw();
  fade();
}
const size = new ResizeObserver(redraw);
const inside = new MutationObserver(() => root && fade());

export async function start(app, wanted) {
  gaps = (await attempt(() => ask("gaps"))) || [];
  // Longer parts are suggested first, as the small cuts in one need no answer once it is gone.
  const untouched = project().cuts.every((c) => c.decision === "open");
  const waiting = project().parts.some((p) => p.choice === "open");
  tab = wanted ?? tab ?? (untouched && waiting ? "parts" : "cuts");
  tuned ??= untouched;
  tuner = panel(state, {
    tune: pass.tune,
    rest: pass.rest,
    find: pass.find,
    more: pass.listening(),
    finder: parts.finder(),
    episode: () => {
      stop();
      episode();
    },
  });
  pass.reload();
  root = build();
  settings(tuned);
  app.replaceChildren(root);
  go(tab);
  size.observe(app);
  size.observe($("bench"));
  if (tracks().some((t) => t.gaps.length)) tip("gaps");
  for (const node of [$("bench"), tuner.node]) {
    node.addEventListener("scroll", fade, true);
    node.addEventListener("toggle", fade, true);
    inside.observe(node, { childList: true, subtree: true });
  }
  peaks = (await attempt(() => ask("overview", { steps: 1600 }))) || [];
  whole();
}

export function stop() {
  if (root) VIEWS[tab].stop();
  size.disconnect();
  inside.disconnect();
  root = null;
}

// Another episode starts from the beginning.
export function forget() {
  tab = null;
  tuned = null;
  kept = null;
  [peaks, gaps] = [[], []];
  for (const one of Object.values(VIEWS)) one.forget();
}
