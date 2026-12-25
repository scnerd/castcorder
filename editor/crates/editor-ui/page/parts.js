// Longer parts that may not belong in the episode, shown as what is said in them (L1 to L4).
import { ask, attempt, button, change, el, show, state } from "/app.js";
import { clock, drawPart } from "/draw.js";
import * as editor from "/editor.js";
import { tracks, update } from "/editor.js";

const CHUNK = 40; // seconds of sound asked for at a time
const BESIDE = 25; // seconds of words shown on either side of a part

let root = null;
let shown = ""; // what the page was made from, so that it is only made again if that changed
let open = null; // the id of the part that is unfolded
let heard = null; // the word that was picked: {from, to, node}
let context = null;
let source = null;
let turn = 0;
let playing = null; // {id, which, again}: what is played, and how to play it once more
let last = null; // what was played last
let screen = null; // the picture of the part that is unfolded: {part, node, view}

const project = () => state.project;
const parts = () => project().parts;

// ---- sound

export function quiet() {
  turn++;
  if (source) source.stop();
  source = null;
  playing = null;
  root?.querySelectorAll(".now").forEach((w) => w.classList.remove("now"));
  labels();
  picture(null);
}

// The button of what is played stops it.
const PLAYS = { before: "Play as recorded", after: "Play with it cut" };
function labels() {
  root?.querySelectorAll("[data-play]").forEach((b) => {
    const [id, which] = b.dataset.play.split(" ");
    b.textContent = playing?.id === +id && playing.which === which ? "Stop" : PLAYS[which];
  });
}

function begin(id, which, again) {
  quiet();
  playing = last = { id, which, again };
  labels();
  return turn;
}

// Shows where the sound is, at `t` in the recording.
function moment(id, t) {
  root?.querySelectorAll(".word").forEach((w) => w.classList.toggle("now", +w.dataset.from <= t && +w.dataset.to > t));
  picture(t);
  editor.at(t);
  const part = parts().find((p) => p.id === id);
  // Half a minute of a long one is enough to know what it is.
  if (part && !part.heard && t < part.cut_in && t > Math.min(part.cut_in - 0.3, part.cut_out + 30)) listened(part);
}

async function listened(part) {
  part.heard = true;
  root.querySelector(`[data-badge="${part.id}"]`)?.remove();
  await attempt(() => ask("heard", part.id));
}

async function mixed(from, to) {
  const all = await Promise.all(tracks().map((t) => ask("audio", { track: t.index, from, to })));
  const sound = all.map((a) => new Float32Array(a));
  const mix = new Float32Array(Math.max(1, ...sound.map((s) => s.length)));
  for (const one of sound) for (let i = 0; i < one.length; i++) mix[i] += one[i];
  return mix;
}

// Plays samples and waits for their end. False if something else was played meanwhile.
async function sound(data, mine, tick) {
  if (mine !== turn) return false;
  const rate = project().rate;
  if (context?.sampleRate !== rate) {
    context?.close();
    context = new AudioContext({ sampleRate: rate });
  }
  if (context.state === "suspended") await context.resume();
  if (mine !== turn) return false;
  const buffer = context.createBuffer(1, data.length, rate);
  buffer.copyToChannel(data, 0);
  const own = context.createBufferSource();
  own.buffer = buffer;
  own.connect(context.destination);
  source = own;
  const begun = context.currentTime;
  const timer = tick && setInterval(() => mine === turn && tick(context.currentTime - begun), 60);
  await new Promise((done) => {
    own.onended = done;
    own.start();
  });
  clearInterval(timer);
  return mine === turn;
}

// Plays the recording from `from` until `to`, a piece at a time.
async function playFrom(id, from, to, which = "words") {
  const mine = begin(id, which, () => playFrom(id, from, to, which));
  // The first piece is short, so it starts at once. The next one is fetched meanwhile.
  const piece = (at, long) => at < to && attempt(() => mixed(at, Math.min(at + long, to)));
  let next = piece(from, 8);
  for (let at = from, long = 8; at < to; at += long, long = CHUNK) {
    const data = await next;
    if (!data || mine !== turn) return;
    next = piece(at + long, CHUNK);
    if (!(await sound(data, mine, (t) => moment(id, at + t)))) return;
  }
  quiet();
}

const beside = () => Math.max(2, state.preferences.around);
const playPart = (part) =>
  playFrom(
    part.id,
    Math.max(0, part.cut_out - beside()),
    Math.min(project().length, part.cut_in + beside()),
    "before",
  );

// The episode across the cut, with its fade.
async function playJoin(part) {
  const mine = begin(part.id, "after", () => playJoin(part));
  const around = beside();
  const rate = project().rate;
  const half = part.fade / 2;
  const nothing = new Float32Array(0);
  const both = await attempt(() =>
    Promise.all([
      part.cut_out > 0 ? mixed(Math.max(0, part.cut_out - around), part.cut_out + half) : nothing,
      part.cut_in < project().length ? mixed(part.cut_in - half, part.cut_in + around) : nothing,
    ]),
  );
  if (!both) return;
  const [before, after] = both;
  const fade = Math.min(before.length, after.length, Math.round(part.fade * rate));
  const start = before.length - fade;
  const out = new Float32Array(Math.max(1, start + after.length));
  for (let i = 0; i < before.length; i++) {
    const q = Math.max(0, (i - start) / Math.max(1, fade));
    out[i] += before[i] * Math.cos((q * Math.PI) / 2);
  }
  for (let i = 0; i < after.length; i++) {
    const q = Math.min(1, i / Math.max(1, fade));
    out[start + i] += after[i] * (fade ? Math.sin((q * Math.PI) / 2) : 1);
  }
  const from = Math.max(0, part.cut_out - around);
  const jump = (start + fade / 2) / rate;
  const tick = (t) => moment(null, t < jump ? from + t : t + (part.cut_in - half - start / rate));
  if (await sound(out, mine, tick)) quiet();
}

// Plays it, or stops it if it is playing. Its words are shown, to be read along.
async function press(part, which) {
  if (playing?.id === part.id && playing.which === which) return quiet();
  if (open !== part.id) {
    quiet();
    open = part.id;
    await update();
  }
  await (which === "before" ? playPart(part) : playJoin(part));
}

// ---- the page

const length = (s) => (s < 60 ? `${s.toFixed(0)} s` : `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`);
const CHOICES = [
  ["keep", "Keep"],
  ["cut", "Cut"],
  ["outtake", "Cut, save as outtake"],
];
const WHY = {
  before: (why) => `The show seems to start with "${why}"`,
  after: (why) => `The show seems to end with "${why}"`,
  retake: (why) => `"${why}" is said again right after`,
  talk: (why) => `Someone says "${why}"`,
};

const sentence = (text) => text.charAt(0).toUpperCase() + text.slice(1).replace(/\.$/, "");

async function move(part, from, to) {
  quiet();
  if (await change("part", { part, from, to })) await update();
}

// What is said around a part, a line for each time someone starts. Words that go are struck out.
async function transcript(part) {
  const box = el("div", { class: "words", role: "group", "aria-label": "What is said" });
  const from = Math.max(0, part.cut_out - BESIDE);
  const to = Math.min(project().length, part.cut_in + BESIDE);
  const around = await attempt(() => ask("around", { from, to }));
  if (!around) return box;
  let line = null;
  let who = null;
  let last = 0;
  for (const [track, text, a, b] of around.words.sort((x, y) => x[2] - y[2])) {
    if (track !== who || a - last > 4) {
      line = el(
        "p",
        {},
        el("span", { class: "soft" }, `${clock(a)} ${project().tracks[track].name}`),
        " ",
      );
      box.append(line);
      who = track;
    }
    last = b;
    const middle = (a + b) / 2;
    const gone = middle > part.cut_out && middle < part.cut_in;
    const word = el("button", { type: "button", class: `word${gone ? " gone" : ""}` }, text);
    word.dataset.from = a;
    word.dataset.to = b;
    line.append(word, " ");
  }
  return box;
}

// The tracks around a part, with its edges to drag. A click plays from there.
async function waves(part) {
  const node = el("canvas", { role: "img", "aria-label": "The tracks around this part. Drag its edges, or click to play from there." });
  const from = Math.max(0, part.cut_out - BESIDE);
  const to = Math.min(project().length, part.cut_in + BESIDE);
  const peaks = (await attempt(() => ask("overview", { steps: 1200, from, to }))) || [];
  const view = { peaks, tracks: tracks(), from, to, cut_out: part.cut_out, cut_in: part.cut_in, out: part.choice === "cut" || part.choice === "outtake" };
  let edge = null; // the one that is dragged
  const at = (e) => {
    const box = node.getBoundingClientRect();
    return from + ((e.clientX - box.left) / box.width) * (to - from);
  };
  const near = (e) => {
    const reach = ((to - from) / node.clientWidth) * 9;
    const [a, b] = [Math.abs(at(e) - view.cut_out), Math.abs(at(e) - view.cut_in)];
    if (Math.min(a, b) > reach) return null;
    return a < b ? "cut_out" : "cut_in";
  };
  let moved = false;
  node.addEventListener("pointerdown", (e) => {
    edge = near(e);
    moved = false;
    if (!edge) return;
    e.preventDefault();
    quiet();
    node.setPointerCapture(e.pointerId);
  });
  node.addEventListener("pointermove", (e) => {
    if (!edge) {
      node.style.cursor = near(e) ? "ew-resize" : "pointer";
      return;
    }
    moved = true;
    const t = Math.max(from, Math.min(to, at(e)));
    view[edge] = edge === "cut_out" ? Math.min(t, view.cut_in - 0.2) : Math.max(t, view.cut_out + 0.2);
    picture(null);
  });
  node.addEventListener("pointerup", (e) => {
    const was = edge;
    edge = null;
    if (!was) return void playFrom(part.id, at(e), to);
    if (!moved) return;
    const [a, b] = part.said;
    if (was === "cut_out") move({ there: part.id }, view.cut_out, Math.max(b, view.cut_out + 0.1));
    else move({ there: part.id }, Math.min(a, view.cut_in - 0.1), view.cut_in);
  });
  node.addEventListener("pointercancel", () => {
    edge = null;
    Object.assign(view, { cut_out: part.cut_out, cut_in: part.cut_in });
    picture(null);
  });
  return { node, view };
}

function picture(head) {
  if (!screen?.node.isConnected) return;
  drawPart(screen.node, { ...screen.view, head });
}
export const redraw = () => picture(null);

async function unfold(part) {
  const [words, shown] = await Promise.all([transcript(part), waves(part)]);
  const end = Math.min(project().length, part.cut_in + BESIDE);
  const tools = [
    button("Cut starts here", () => heard && move({ there: part.id }, heard.from, Math.max(part.said[1], heard.to))),
    button("Cut ends here", () => heard && move({ there: part.id }, Math.min(part.said[0], heard.from), heard.to)),
  ];
  const hint = el("p", { class: "soft" }, "Click a word to hear it from there. The words light up as they are said.");
  const enable = () => {
    tools.forEach((b) => (b.disabled = !heard));
  };
  words.addEventListener("click", (e) => {
    const node = e.target.closest(".word");
    if (!node) return;
    heard?.node.setAttribute("aria-pressed", "false");
    node.setAttribute("aria-pressed", "true");
    heard = { from: +node.dataset.from, to: +node.dataset.to, node };
    enable();
    playFrom(part.id, Math.max(0, heard.from - 0.1), end);
  });
  heard = null;
  enable();
  screen = shown;
  return el("div", { class: "unfolded" }, shown.node, words, el("div", { class: "row" }, ...tools, hint));
}

async function card(part) {
  const why = part.quoted ? WHY[part.kind](part.why) : sentence(part.why) || "You pointed this out";
  const choose = (choice) => async () => {
    quiet();
    if (!(await change("choose", [part.id, part.choice === choice ? "open" : choice]))) return;
    // On to the next one that is not answered.
    if (open === part.id) open = parts().find((p) => p.choice === "open")?.id ?? null;
    await update();
  };
  const isOpen = open === part.id;
  const mark = async (marker) => {
    const playedOn = playing;
    if (!(await change("mark_part", [part.id, marker]))) return;
    if (!playedOn) return update();
    // The sound goes on, so only this changes.
    Object.assign(part, { marker });
    row.replaceWith((row = marking()));
    shown = made();
    update();
  };
  const marking = () =>
    el(
      "div",
      { class: "row" },
      button("Marker", () => mark(part.marker === null ? "" : null), { "aria-pressed": String(part.marker !== null) }),
      part.marker === null
        ? el("p", { class: "soft" }, "Puts a marker there in the edit, whether it stays or goes.")
        : el("input", {
            type: "text",
            value: part.marker,
            placeholder: "Note on the marker (optional)",
            "aria-label": "Note on the marker",
            onchange: (e) => mark(e.target.value.trim()),
          }),
    );
  let row = marking();
  return el(
    "li",
    { class: `part ${part.choice}` },
    el(
      "button",
      {
        type: "button",
        class: "open",
        "aria-expanded": String(isOpen),
        onclick: async () => {
          quiet();
          open = isOpen ? null : part.id;
          await update();
        },
      },
      el("b", {}, `${part.title}, ${length(part.cut_in - part.cut_out)}`),
      el("span", {}, `${clock(part.cut_out)} to ${clock(part.cut_in)}. ${why}.`),
      part.heard ? null : el("span", { class: "badge", "data-badge": part.id }, "Not heard yet"),
    ),
    el(
      "div",
      { class: "row" },
      ...Object.entries(PLAYS).map(([which, text]) =>
        button(text, () => press(part, which), { "data-play": `${part.id} ${which}` }),
      ),
      el(
        "span",
        { class: "row", role: "group", "aria-label": "What happens to it" },
        ...CHOICES.map(([choice, text]) =>
          button(text, choose(choice), { "aria-pressed": String(part.choice === choice) }),
        ),
      ),
    ),
    row,
    isOpen ? await unfold(part) : null,
  );
}

// Where nothing was found, the person can say where the show starts or ends.
function pointOut(kind, text) {
  if (parts().some((p) => p.kind === kind)) return null;
  return button(text, async () => {
    const end = project().length;
    const [from, to] = kind === "before" ? [0, Math.min(5, end / 2)] : [Math.max(end - 5, end / 2), end];
    if (!(await change("part", { part: { new: kind }, from, to }))) return;
    open = parts().find((p) => p.kind === kind)?.id ?? null;
    await update();
  });
}

// The person's own language model can read the words for more. Nothing is sent before they ask.
function helper() {
  const { helper } = state.preferences;
  const field = (name, text, type = "text") => [
    el("label", { for: `helper-${name}` }, text),
    el("input", { id: `helper-${name}`, type, value: helper[name], autocomplete: "off", spellcheck: false }),
  ];
  const look = async (e) => {
    e.preventDefault();
    quiet();
    const wanted = {};
    for (const name of ["url", "model", "key"])
      wanted[name] = root.querySelector(`#helper-${name}`).value.trim();
    const kept = await attempt(() => ask("preferences", { ...state.preferences, helper: wanted }));
    if (!kept) return;
    if (await change("ask_helper")) show("parts");
  };
  return el(
    "details",
    { class: "helper" },
    el("summary", {}, "Have a language model look for more"),
    el(
      "p",
      { class: "soft" },
      "Sends the words, not the sound, to the model you name here. It starts out as Ollama on this computer, so the words stay here. Any server with an OpenAI-style API works. Small models are often wrong, so expect to keep most of what it finds.",
    ),
    el(
      "form",
      { onsubmit: look },
      el(
        "div",
        { class: "fields" },
        ...field("url", "Address"),
        ...field("model", "Model"),
        ...field("key", "Key, if it needs one", "password"),
      ),
      el("div", { class: "row" }, el("button", { type: "submit", class: "b" }, "Look for more")),
    ),
  );
}

const made = () => JSON.stringify([open, parts().map((p) => ({ ...p, heard: false }))]);

let drawn = 0;
export async function render() {
  if (!root) return;
  const part = parts().find((p) => p.id === open);
  const count = (...choices) => parts().filter((p) => choices.includes(p.choice)).length;
  const tally = `${count("cut", "outtake")} cut, ${count("keep")} kept, ${count("open")} to go`;
  editor.where(part ? `${part.title}, ${length(part.cut_in - part.cut_out)}` : "", parts().length ? tally : "");
  if (!playing) editor.at(part?.cut_out ?? null);
  if (shown === made()) return;
  shown = made();
  const mine = ++drawn;
  // Whichever of the two scrolls, see app.css.
  const box = root.parentElement;
  const [top, inner] = [scrollY, box.scrollTop];
  const cards = await Promise.all(parts().map(card));
  if (!root || mine !== drawn) return;
  root.replaceChildren(
    el(
      "p",
      { class: "soft" },
      cards.length
        ? "These may not belong in the episode, going by what is said. Play them to be sure. Each one stays in unless you cut it, and comes back whole, with the cuts inside it, if you change your mind."
        : "Nothing was found that sounds like chatter around the show, a retake or production talk.",
    ),
    el("ul", { class: "parts" }, ...cards),
    el(
      "div",
      { class: "row" },
      pointOut("before", "Say where the show starts"),
      pointOut("after", "Say where the show ends"),
    ),
    helper(),
  );
  scrollTo(0, top);
  box.scrollTop = inner;
  labels();
  picture(null);
}

// Space plays again what was played last, or stops it.
addEventListener("keydown", (e) => {
  if (!root || e.key !== " " || e.target.matches("input,select,summary")) return;
  if (!playing && (!last || e.target.matches("button"))) return;
  e.preventDefault();
  if (e.repeat) return;
  if (playing) quiet();
  else last.again();
});

export function start(bench) {
  root = el("main", { class: "panel", id: "parts" });
  last = null;
  shown = "";
  if (!parts().some((p) => p.id === open)) open = parts().find((p) => p.choice === "open")?.id ?? null;
  bench.replaceChildren(root);
}

export function stop() {
  if (root) quiet();
  root = null;
  screen = null;
}

export const place = () => open;
export const pick = (id) => (open = id);
export function forget() {
  open = null;
}
