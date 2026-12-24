// Opening an episode, setting it up and waiting for it. The fast pass is in pass.js.
import { readColours } from "/draw.js";
import * as parts from "/parts.js";
import * as pass from "/pass.js";

const app = document.getElementById("app");
export let state = null;

// ---- asking the app

export async function ask(call, input) {
  const query = input === undefined ? "" : `?${encodeURIComponent(JSON.stringify(input))}`;
  const answer = await fetch(`/api/${call}${query}`);
  if (!answer.ok) {
    const why = await answer.json().catch(() => ({ error: `The app answered ${answer.status}.` }));
    throw Object.assign(new Error(why.error), { status: answer.status });
  }
  const kind = answer.headers.get("Content-Type") || "";
  return kind.startsWith("application/json") ? answer.json() : answer.arrayBuffer();
}

let quiet;
export function say(text) {
  const box = document.getElementById("say");
  text = String(text);
  box.textContent = text.charAt(0).toUpperCase() + text.slice(1);
  box.hidden = false;
  clearTimeout(quiet);
  quiet = setTimeout(() => (box.hidden = true), 4000 + text.length * 50);
}

// Does something the app may refuse, and says why if it does.
export async function attempt(work) {
  try {
    return await work();
  } catch (error) {
    say(error.message);
    return null;
  }
}

// Asks for a change and takes what the app says everything is now.
export async function change(call, input) {
  const next = await attempt(() => ask(call, input));
  if (next) state = next;
  return Boolean(next);
}

// ---- building the page

// el("p", {class: "soft"}, "text", child, ...). Text is only ever text.
export function el(tag, given = {}, ...inside) {
  const made = document.createElement(tag);
  for (const [name, value] of Object.entries(given)) {
    if (value === null || value === undefined || value === false) continue;
    if (name.startsWith("on")) made.addEventListener(name.slice(2), value);
    else if (name in made && name !== "list" && name !== "form") made[name] = value;
    else made.setAttribute(name, value === true ? "" : value);
  }
  if (given.class) made.className = given.class;
  if (given.for) made.htmlFor = given.for;
  made.append(...inside.filter((i) => i !== null && i !== undefined && i !== false));
  return made;
}

export const button = (text, onclick, more = {}) =>
  el("button", { type: "button", class: "b", onclick, ...more }, text);

const base = (path) => path.split(/[\\/]/).pop();

// ---- opening

async function pick(what, field) {
  try {
    const paths = await ask("pick", { what });
    if (paths?.length) await open(paths);
  } catch (error) {
    if (error.status !== 404 && error.status !== 400) return say(error.message);
    // Not in the app's own window, so there is no file dialog.
    field.hidden = false;
    field.querySelector("input").focus();
  }
}

export async function open(paths) {
  if (await change("open", paths)) show();
}

function home() {
  const typed = el("input", {
    type: "text",
    id: "path",
    "aria-label": "Path of a session, a recording or a folder",
    placeholder: "Path of a session, a recording or a folder",
  });
  const field = el(
    "form",
    {
      class: "row",
      hidden: true,
      onsubmit: (e) => {
        e.preventDefault();
        if (typed.value.trim()) open([typed.value.trim().replace(/^"|"$/g, "")]);
      },
    },
    typed,
    el("button", { class: "b", type: "submit" }, "Open"),
  );
  const recent = (state.recent || []).map((r) => {
    const progress = r.cuts ? `${r.answered} of ${r.cuts} cuts answered` : "not listened to yet";
    const item = el(
      "li",
      {},
      el(
        "button",
        {
          type: "button",
          class: "open",
          disabled: !r.there,
          onclick: async () => (await change("reopen", r.id)) && show(),
        },
        el("b", {}, r.name),
        el("span", {}, `${r.show}, ${r.there ? progress : "its files are gone"}`),
        el("span", {}, r.path),
      ),
      button(
        "Forget",
        async (e) => {
          const sure = e.currentTarget;
          if (sure.textContent !== "Forget its answers?") {
            sure.textContent = "Forget its answers?";
            return;
          }
          if (await change("forget", r.id)) show();
        },
        { class: "link" },
      ),
    );
    return item;
  });
  app.replaceChildren(
    el(
      "main",
      { class: "sheet panel" },
      el("h1", {}, "Tighten an episode"),
      el(
        "p",
        { class: "soft" },
        "Finds ums and long pauses, lets you hear each cut, and writes a new cut copy. Your recordings and sessions are never changed.",
      ),
      el(
        "div",
        { class: "row" },
        button("Open an Audition session", () => pick("session", field), { class: "b go" }),
        button("Open recordings", () => pick("recordings", field)),
      ),
      field,
      recent.length ? el("h2", {}, "Episodes") : null,
      recent.length ? el("ul", { class: "recent" }, ...recent) : null,
    ),
  );
}

// ---- setting up

const NUMBERS = {
  "Ums and joins": [
    ["joins.fade_share", "Fade length, as a share of the quiet around the cut", 0.05, ""],
    ["joins.min_fade", "Shortest fade worth making", 0.05, "s"],
    ["joins.max_fade", "Longest fade", 0.1, "s"],
    ["joins.before_next", "Quiet kept before the next word", 0.05, "s"],
    ["joins.pause", "Pause left where an um was", 0.1, "s"],
  ],
  Pauses: [
    ["pauses.leave", "Leave pauses alone up to", 0.1, "s"],
    ["pauses.longest", "Shorten longer ones to at most", 0.1, "s"],
    ["pauses.share", "Share kept of the time past that limit", 0.1, ""],
  ],
  "Clip edges": [
    ["edges.extend", "Start clips earlier and end them later by", 0.1, "s"],
    ["edges.fade", "Of that, faded", 0.05, "s"],
  ],
};
const TICKS = {
  "Ums and joins": [["ums", "Find ums"]],
  Pauses: [["shorten_pauses", "Shorten long pauses"]],
  "Clip edges": [["soften_edges", "Extend and fade every remaining clip"]],
  "Longer parts": [["parts", "Look for chatter around the show, retakes and production talk"]],
  Markers: [
    ["mark_cuts", "Mark every cut, saying what it did"],
    ["mark_left", "Mark ums that could not be cut, saying why"],
    ["markers_in_files", "Put markers on the clips, in copies of the recordings"],
  ],
};
const KINDS = [
  ["speech", "Someone talking"],
  ["music", "Music: moves, never sliced"],
  ["other", "Other: cut, not listened to"],
];

function setup() {
  const project = state.project;
  const style = structuredClone(project.style);
  const tracks = structuredClone(project.tracks);
  const again = project.cuts !== null;
  let number = 0;
  const name = el("input", { type: "text", id: "name", value: project.name });
  const shows = el(
    "datalist",
    { id: "shows" },
    ...(state.shows || []).map((s) => el("option", { value: s })),
  );
  const which = el("input", { type: "text", id: "show", value: project.show, list: "shows" });
  which.addEventListener("change", async () => {
    if (which.value.trim() === project.show) return;
    project.name = name.value;
    const typed = name.value;
    if (await change("show", which.value)) {
      state.project.name = typed;
      setup();
    }
  });

  const group = (title) => {
    const ticks = (TICKS[title] || []).filter(
      ([key]) => project.session || !["soften_edges", "markers_in_files"].includes(key),
    );
    if (!ticks.length) return null;
    return el(
      "details",
      { open: title !== "Clip edges" && title !== "Markers" },
      el("summary", {}, title),
      el(
        "div",
        { class: "fields" },
        ...ticks.map(([key, text]) =>
          el(
            "label",
            { class: "tick wide" },
            el("input", {
              type: "checkbox",
              name: key,
              checked: style[key],
              onchange: (e) => (style[key] = e.target.checked),
            }),
            text,
          ),
        ),
        ...(NUMBERS[title] || []).flatMap(([key, text, step, unit]) => {
          const [part, field] = key.split(".");
          const id = `n${number++}`;
          return [
            el("label", { for: id }, text),
            el(
              "span",
              { class: "unit" },
              el("input", {
                id,
                name: key,
                type: "number",
                step,
                min: 0,
                value: +style[part][field].toFixed(3),
                onchange: (e) => (style[part][field] = e.target.valueAsNumber),
              }),
              el("span", {}, unit),
            ),
          ];
        }),
      ),
    );
  };

  const go = async (e) => {
    e.preventDefault();
    const wanted = { name: name.value.trim() || project.name, style, tracks };
    if (await change("setup", wanted)) show();
  };
  app.replaceChildren(
    el(
      "form",
      { class: "sheet panel", onsubmit: go },
      el("h1", {}, again ? "Settings for this episode" : "Set up the episode"),
      el(
        "div",
        { class: "fields" },
        el("label", { for: "name" }, "Episode"),
        name,
        again ? null : el("label", { for: "show" }, "Show"),
        again ? null : which,
        shows,
        el(
          "p",
          { class: "soft wide" },
          again
            ? "Cuts you have answered, moved or marked stay as they are. The rest are found again."
            : "The show remembers these settings, and what your answers teach, for its next episode.",
        ),
      ),
      el("h2", {}, "Tracks"),
      el(
        "div",
        { class: "fields" },
        ...tracks.flatMap((track, i) => [
          el("label", { for: `t${i}` }, track.name),
          el(
            "select",
            { id: `t${i}`, onchange: (e) => (track.kind = e.target.value) },
            ...KINDS.map(([value, text]) =>
              el("option", { value, selected: track.kind === value }, text),
            ),
          ),
        ]),
      ),
      group("Ums and joins"),
      group("Pauses"),
      group("Longer parts"),
      group("Clip edges"),
      group("Markers"),
      el(
        "div",
        { class: "row" },
        el("button", { class: "b go", type: "submit" }, again ? "Find cuts again" : "Find cuts"),
        again
          ? button("Back to the pass", () => show("cuts"))
          : button("Open something else", async () => (await change("close")) && show()),
      ),
    ),
  );
  scrollTo(0, 0);
}
export const settings = setup;

// ---- waiting

let waiting;
function wait(after) {
  const stage = el("p", { id: "stage-name" });
  const bar = el("progress", { max: 1, value: 0, "aria-labelledby": "stage-name" });
  app.replaceChildren(
    el(
      "main",
      { class: "sheet panel" },
      el("h1", {}, state.project.name),
      stage,
      bar,
      state.project.cuts ? null : el(
        "p",
        { class: "soft" },
        "Listening to a new recording can take many minutes. What was written down is kept, so it only happens once.",
      ),
      el(
        "div",
        { class: "row" },
        after === "parts"
          ? button("Stop", async () => {
              clearTimeout(waiting);
              if (await change("stop")) show("parts");
            })
          : null,
        button("Open something else", async () => {
          clearTimeout(waiting);
          if (await change("close")) show();
        }),
      ),
    ),
  );
  let [of, since, from] = ["", 0, 0]; // the stage on screen, and when and where it was first seen
  const look = async () => {
    const job = await attempt(() => ask("job"));
    if (!stage.isConnected) return;
    if (job?.running) {
      // Loading the model comes before the first progress and is no measure of the rest.
      if (job.stage !== of || !from) [of, since, from] = [job.stage, Date.now(), job.done];
      const took = (Date.now() - since) / 1000;
      const left = (took / (job.done - from)) * (1 - job.done);
      // Early guesses are wild, and the last seconds need none.
      const known = job.done - from > 0.1 || (took > 60 && job.done > from);
      const guess = took > 5 && known && left > 20;
      stage.textContent =
        `${job.stage}, ${Math.round(job.done * 100)}%` +
        (guess ? `, about ${left < 90 ? "a minute" : `${Math.round(left / 60)} minutes`} left` : "");
      bar.value = job.done;
    } else if (job) {
      if (await change("state")) show(after);
      return;
    }
    waiting = setTimeout(look, 400);
  };
  look();
}

// ---- which of them

let told = 0; // the last job whose failure was shown
export function show(first) {
  pass.stop();
  parts.stop();
  const { project, job, preferences } = state;
  document.documentElement.dataset.theme = preferences.theme;
  readColours();
  document.title = project ? `${project.name} - Podcast editor` : "Podcast editor";
  if (!project) return home();
  if (job.running) return wait(first);
  if (job.error && told !== job.number) {
    told = job.number;
    say(job.error);
  }
  if (!project.cuts) return setup();
  // Longer parts come first, because the small cuts in them need no answer once they are gone.
  const untouched = project.cuts.every((c) => c.decision === "open");
  const waiting = project.parts.some((p) => p.choice === "open");
  if (first === "parts" || (first !== "cuts" && untouched && waiting))
    return parts.start(app, () => show("cuts"));
  pass.start(app);
}

// Files dropped on the app's window. An episode that is open stays: it may be a slip of the hand.
addEventListener("given", (e) => {
  if (state.project) return say("Close this episode before opening another");
  open(e.detail);
});

const dark = matchMedia("(prefers-color-scheme:dark)");
dark.addEventListener("change", () => {
  readColours();
  pass.redraw();
});
if (await change("state")) show();
