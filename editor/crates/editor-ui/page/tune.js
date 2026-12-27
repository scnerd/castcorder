// The show's settings, beside the timeline: what they do is seen and heard while they change (D7).
import { button, el } from "/app.js";

// What is set, its name, the slider's ends and step, and the unit.
const GROUPS = [
  {
    title: "Ums",
    ticks: [
      ["ums", "Find ums"],
      ["talked_over", "Silence ums under other speech"],
    ],
    kind: "um",
    numbers: [["joins.pause", "Pause left in its place", 0, 3, 0.05, "s"]],
  },
  {
    title: "Pauses",
    tick: ["shorten_pauses", "Shorten long pauses"],
    kind: "pause",
    numbers: [
      ["pauses.leave", "Keep pauses up to", 0.3, 5, 0.1, "s"],
      ["pauses.longest", "Shorten to at most", 0.1, 5, 0.1, "s"],
      ["pauses.share", "Share of the excess to keep", 0, 1, 0.05, ""],
    ],
  },
  {
    title: "Sounds",
    tick: ["noises", "Find sounds while not talking"],
    kind: "noise",
  },
  {
    title: "Fades",
    numbers: [
      ["joins.fade_share", "Length, as a share of the quiet", 0.05, 1, 0.05, ""],
      ["joins.min_fade", "Shortest", 0, 1, 0.05, "s"],
      ["joins.max_fade", "Longest", 0.1, 3, 0.05, "s"],
      ["joins.before_next", "Quiet before the next word", 0, 1, 0.05, "s"],
    ],
  },
  {
    title: "Longer parts",
    tick: ["parts", "Suggest longer parts to cut"],
  },
  {
    title: "Clip edges",
    session: true,
    written: true,
    tick: ["soften_edges", "Extend and fade clips"],
    numbers: [
      ["edges.extend", "Extend by", 0, 3, 0.05, "s"],
      ["edges.fade", "Fade", 0, 3, 0.05, "s"],
    ],
  },
  {
    title: "Markers",
    written: true,
    ticks: [
      ["mark_cuts", "Mark cuts"],
      ["mark_left", "Mark ums that could not be cut"],
      ["markers_in_files", "Put markers on the clips", true],
    ],
  },
];

// What is only needed once is behind a "?" (docs/ui-text.md).
const HINTS = {
  talked_over: "Silences only the speaker of the um, and takes out no time",
  noises: "Creaks and bumps. Each is silenced on its own track, and takes out no time.",
  "joins.pause": "How long the pause is where an um was cut",
  "pauses.share": "How much of a pause is kept beyond the longest one allowed: 0 cuts all of it",
  "joins.fade_share": "How much of the quiet around a cut the crossfade takes",
  parts: "Chatter before and after the show, retakes and production talk",
  soften_edges: "Starts every clip earlier and ends it later, with a fade",
  mark_cuts: "A marker at every cut that says what was cut",
  mark_left: "A marker that says why it could not be cut",
  markers_in_files: "The markers move with the clips. They are saved in copies of the recordings.",
};

// The "?" of a setting and what it shows, or nothing if its name says it all.
function help(key) {
  if (!HINTS[key]) return [];
  const text = el("p", { class: "soft hint", hidden: true }, HINTS[key]);
  const mark = button("?", () => {
    text.hidden = !text.hidden;
    mark.setAttribute("aria-expanded", String(!text.hidden));
  }, { class: "info", title: HINTS[key], "aria-label": "Help", "aria-expanded": "false" });
  return [mark, text];
}

const sum = (all) => all.filter((c) => !c.quiet).reduce((t, c) => t + c.cut.cut_in - c.cut.cut_out, 0);
const time = (s) => (s < 60 ? `${s.toFixed(1)} s` : `${Math.floor(s / 60)} min ${Math.floor(s % 60)} s`);

// What the settings come to: a text, and the number in it that can be compared.
function impact({ cuts, left, parts }) {
  const [ums, pauses, sounds] = ["um", "pause", "noise"].map((kind) => cuts.filter((c) => c.kind === kind));
  const fades = cuts.filter((c) => c.decision === "open").map((c) => c.cut.fade);
  fades.sort((a, b) => a - b);
  const typical = fades[fades.length >> 1]?.toFixed(2);
  const count = (n, what) => `${n} ${what}${n === 1 ? "" : "s"}`;
  return {
    all: [`${count(ums.length + pauses.length, "cut")}, ${time(sum(cuts))} in all`, time(sum(cuts))],
    Ums: [`${count(ums.length, "um")} to cut${left ? `, ${left} can't be cut cleanly` : ""}`, ums.length],
    Pauses: [
      `${count(pauses.length, "pause")} to shorten, ${time(sum(pauses))} less`,
      `${pauses.length}, ${time(sum(pauses))}`,
    ],
    Sounds: [`${count(sounds.length, "sound")} to silence`, sounds.length],
    Fades: fades.length ? [`Typical length ${typical} s`, `${typical} s`] : ["", ""],
    "Longer parts": [`${count(parts.length, "part")} found`, parts.length],
  };
}

// The panel. `tune(style)` is called while a slider moves, `rest()` when it is let go, `find(kind)`
// to show a cut of that kind, `episode()` to change the episode's name and tracks,
// `finder` goes with the longer parts, and `more` is shown below the rest.
export function panel(state, { tune, rest, find, episode, finder, more }) {
  let style = structuredClone(state.project.style);
  const session = state.project.session;
  const opened = impact(state.project);
  const inputs = []; // [what to do when the settings were changed elsewhere]
  const texts = {};
  let sliding = false;

  const read = (key) => key.split(".").reduce((part, name) => part[name], style);
  const set = (key, value) => {
    const [part, field] = key.split(".");
    if (field) style[part][field] = value;
    else style[part] = value;
    // The two ends of a fade push each other along.
    if (key === "joins.min_fade") style.joins.max_fade = Math.max(style.joins.max_fade, value);
    if (key === "joins.max_fade") style.joins.min_fade = Math.min(style.joins.min_fade, value);
    fill(key);
    tune(style);
  };
  const fill = (except) => inputs.forEach(([key, take]) => key !== except && take(read(key)));

  const tick = ([key, text, only]) => {
    if (only && !session) return null;
    const box = el("input", {
      type: "checkbox",
      name: key,
      onchange: () => {
        set(key, box.checked);
        rest();
      },
    });
    inputs.push([key, (value) => (box.checked = value)]);
    return el("div", { class: "ticked" }, el("label", { class: "tick" }, box, text), ...help(key));
  };
  const number = ([key, text, min, max, step, unit]) => {
    const id = key.replace(".", "-");
    const slider = el("input", {
      type: "range",
      min,
      max,
      step,
      "aria-label": text,
      oninput: () => {
        sliding = true;
        exact.value = slider.value;
        set(key, slider.valueAsNumber);
      },
      onchange: () => {
        sliding = false;
        rest();
      },
    });
    const exact = el("input", {
      type: "number",
      id,
      name: key,
      min: 0,
      step,
      onchange: () => {
        if (!Number.isFinite(exact.valueAsNumber)) return fill();
        slider.value = exact.value;
        set(key, exact.valueAsNumber);
        rest();
      },
    });
    inputs.push([
      key,
      (value) => {
        slider.value = value;
        if (document.activeElement !== exact) exact.value = +value.toFixed(3);
      },
    ]);
    return el(
      "div",
      { class: "knob" },
      el("div", { class: "ticked" }, el("label", { for: id }, text), ...help(key)),
      slider,
      el("span", { class: "unit" }, exact, el("span", {}, unit)),
    );
  };
  const group = ({ title, tick: one, ticks = one ? [one] : [], numbers = [], kind, ...is }) => {
    if (is.session && !session) return null;
    texts[title] = el("p", { class: "impact" });
    return el(
      "details",
      { open: !is.written, "data-group": title },
      el("summary", {}, title),
      texts[title],
      ...ticks.map(tick),
      ...numbers.map(number),
      title === "Longer parts" ? finder : null,
      kind ? button(`Show ${{ um: "an um", pause: "a pause", noise: "a sound" }[kind]}`, () => find(kind), { class: "b small" }) : null,
    );
  };

  texts.all = el("p", { class: "impact", "aria-live": "polite" });
  const note = el("p", { class: "note", role: "status" });
  const node = el(
    "aside",
    { id: "tune", class: "panel", "aria-label": "Settings" },
    texts.all,
    note,
    ...GROUPS.map(group),
    more,
    el(
      "p",
      { class: "soft" },
      "Saved for this show. Cuts you have answered do not change.",
    ),
    el(
      "div",
      { class: "row" },
      button("Reset to defaults", () => {
        const { hearing, prompt } = style;
        style = { ...structuredClone(state.defaults), hearing, prompt };
        fill();
        tune(style);
        rest();
      }),
      button("Name and tracks", episode),
    ),
  );

  return {
    node,
    // Shows what the settings are and do now.
    sync(now, busy) {
      if (!busy && !sliding) style = structuredClone(now.project.style);
      if (!busy && !sliding) fill();
      for (const [title, [text, short]] of Object.entries(impact(now.project))) {
        const was = opened[title][1];
        texts[title].textContent = text + (short === was || was === "" ? "" : ` (was ${was})`);
      }
    },
    say: (text) => (note.textContent = text),
    // Unfolds what only matters when the edit is written.
    written() {
      node.querySelectorAll("details").forEach((d) => (d.open = ["Clip edges", "Markers"].includes(d.dataset.group)));
      node.querySelector('[data-group="Markers"]').scrollIntoView({ block: "nearest" });
    },
  };
}
