// Longer parts that may not belong in the episode, shown as what is said in them (L1 to L4).
import { ask, attempt, button, change, el, show, state } from "/app.js";
import { clock } from "/draw.js";

const CHUNK = 40; // seconds of sound asked for at a time
const BESIDE = 25; // seconds of words shown on either side of a part

let root = null;
let leave = null; // what to do when the person is done here
let open = null; // the id of the part that is unfolded
let heard = null; // the word that was picked: {from, to, node}
let context = null;
let source = null;
let turn = 0;

const project = () => state.project;
const parts = () => project().parts;

// ---- sound

function quiet() {
  turn++;
  if (source) source.stop();
  source = null;
  root?.querySelectorAll(".now").forEach((w) => w.classList.remove("now"));
}

async function mixed(from, to) {
  const tracks = project()
    .tracks.map((t, index) => ({ ...t, index }))
    .filter((t) => t.kind !== "music");
  const all = await Promise.all(tracks.map((t) => ask("audio", { track: t.index, from, to })));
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

async function playFrom(from) {
  quiet();
  const mine = turn;
  const words = [...root.querySelectorAll(".word")];
  for (let at = from; at < project().length; at += CHUNK) {
    const data = await attempt(() => mixed(at, Math.min(at + CHUNK, project().length)));
    const went =
      data &&
      (await sound(data, mine, (t) =>
        words.forEach((w) => w.classList.toggle("now", +w.dataset.from <= at + t && +w.dataset.to > at + t)),
      ));
    if (!went) return;
  }
  quiet();
}

// The episode across the cut, with its fade.
async function playJoin(part) {
  quiet();
  const mine = turn;
  const around = Math.max(2, state.preferences.around);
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
  if (await sound(out, mine)) quiet();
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
  if (await change("part", { part, from, to })) await render();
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

async function unfold(part) {
  const [words] = [await transcript(part)];
  const tools = [
    button("Play from this word", () => heard && playFrom(heard.from)),
    button("Cut starts here", () => heard && move({ there: part.id }, heard.from, Math.max(part.said[1], heard.to))),
    button("Cut ends here", () => heard && move({ there: part.id }, Math.min(part.said[0], heard.from), heard.to)),
  ];
  const hint = el("p", { class: "soft" }, "Pick a word to play from it or to move an edge there.");
  const enable = () => {
    tools.forEach((b) => (b.disabled = !heard));
    hint.hidden = Boolean(heard);
  };
  words.addEventListener("click", (e) => {
    const node = e.target.closest(".word");
    if (!node) return;
    heard?.node.setAttribute("aria-pressed", "false");
    node.setAttribute("aria-pressed", "true");
    heard = { from: +node.dataset.from, to: +node.dataset.to, node };
    enable();
  });
  heard = null;
  enable();
  return el(
    "div",
    { class: "unfolded" },
    words,
    el(
      "div",
      { class: "row" },
      button("Play the join", () => playJoin(part)),
      button("Stop", quiet),
      ...tools,
      hint,
    ),
  );
}

async function card(part) {
  const why = part.quoted ? WHY[part.kind](part.why) : sentence(part.why) || "You pointed this out";
  const choose = (choice) => async () => {
    quiet();
    if (!(await change("choose", [part.id, part.choice === choice ? "open" : choice]))) return;
    // On to the next one that is not answered.
    if (open === part.id) open = parts().find((p) => p.choice === "open")?.id ?? null;
    await render();
  };
  const isOpen = open === part.id;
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
          await render();
        },
      },
      el("b", {}, `${part.title}, ${length(part.cut_in - part.cut_out)}`),
      el("span", {}, `${clock(part.cut_out)} to ${clock(part.cut_in)}. ${why}.`),
    ),
    el(
      "div",
      { class: "row", role: "group", "aria-label": "What happens to it" },
      ...CHOICES.map(([choice, text]) =>
        button(text, choose(choice), { "aria-pressed": String(part.choice === choice) }),
      ),
    ),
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
    await render();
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

let drawn = 0;
async function render() {
  const mine = ++drawn;
  const top = scrollY;
  const cards = await Promise.all(parts().map(card));
  if (!root || mine !== drawn) return;
  root.replaceChildren(
    el("h1", {}, "Longer parts"),
    el(
      "p",
      { class: "soft" },
      cards.length
        ? "These may not belong in the episode, going by what is said. Each one stays in unless you cut it."
        : "Nothing was found that sounds like chatter around the show, a retake or production talk.",
    ),
    el("ul", { class: "parts" }, ...cards),
    helper(),
    el(
      "div",
      { class: "row" },
      button("Go to the cuts", () => leave(), { class: "b go", id: "cuts" }),
      button("Undo", async () => {
        quiet();
        if (await change("undo")) await render();
      }, { disabled: !state.undo }),
      pointOut("before", "Say where the show starts"),
      pointOut("after", "Say where the show ends"),
    ),
  );
  scrollTo(0, top);
}

export async function start(app, done) {
  root = el("main", { class: "sheet panel", id: "parts" });
  leave = done;
  open = parts().find((p) => p.choice === "open")?.id ?? null;
  app.replaceChildren(root);
  await render();
}

export function stop() {
  if (root) quiet();
  root = null;
}
