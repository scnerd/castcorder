// The show's settings, beside the timeline: what they do is seen and heard while they change (D7).
import { button, el } from "/app.js";

// What is set, its name, the slider's ends and step, and the unit.
const GROUPS = [
  {
    title: "Ums",
    ticks: [
      ["ums", "Find ums"],
      ["talked_over", "Silence those that someone else talks over"],
    ],
    kind: "um",
    numbers: [["joins.pause", "Pause left where an um was", 0, 3, 0.05, "s"]],
  },
  {
    title: "Pauses",
    tick: ["shorten_pauses", "Shorten long pauses"],
    kind: "pause",
    numbers: [
      ["pauses.leave", "Leave pauses alone up to", 0.3, 5, 0.1, "s"],
      ["pauses.longest", "Shorten longer ones to at most", 0.1, 5, 0.1, "s"],
      ["pauses.share", "Share kept of the time past that limit", 0, 1, 0.05, ""],
    ],
  },
  {
    title: "Fades",
    numbers: [
      ["joins.fade_share", "Length, as a share of the quiet around the cut", 0.05, 1, 0.05, ""],
      ["joins.min_fade", "Shortest", 0, 1, 0.05, "s"],
      ["joins.max_fade", "Longest", 0.1, 3, 0.05, "s"],
      ["joins.before_next", "Quiet kept before the next word", 0, 1, 0.05, "s"],
    ],
  },
  {
    title: "Longer parts",
    tick: ["parts", "Look for chatter around the show, retakes and production talk"],
  },
  {
    title: "Clip edges",
    session: true,
    written: true,
    tick: ["soften_edges", "Extend and fade every remaining clip"],
    numbers: [
      ["edges.extend", "Start clips earlier and end them later by", 0, 3, 0.05, "s"],
      ["edges.fade", "Of that, faded", 0, 3, 0.05, "s"],
    ],
  },
  {
    title: "Markers",
    written: true,
    ticks: [
      ["mark_cuts", "Mark every cut, saying what it did"],
      ["mark_left", "Mark ums that could not be cut, saying why"],
      ["markers_in_files", "Put markers on the clips, in copies of the recordings", true],
    ],
  },
];

const sum = (all) => all.filter((c) => !c.quiet).reduce((t, c) => t + c.cut.cut_in - c.cut.cut_out, 0);
const time = (s) => (s < 60 ? `${s.toFixed(1)} s` : `${Math.floor(s / 60)} min ${Math.floor(s % 60)} s`);

// What the settings come to: a text, and the number in it that can be compared.
function impact({ cuts, left, parts }) {
  const of = (kind) => cuts.filter((c) => (c.kind === "um") === (kind === "um"));
  const [ums, pauses] = [of("um"), of("pause")];
  const fades = cuts.filter((c) => c.decision === "open").map((c) => c.cut.fade);
  fades.sort((a, b) => a - b);
  const typical = fades[fades.length >> 1]?.toFixed(2);
  const count = (n, what) => `${n} ${what}${n === 1 ? "" : "s"}`;
  return {
    all: [`${count(cuts.length, "cut")}, ${time(sum(cuts))} shorter with all of them`, time(sum(cuts))],
    Ums: [`${count(ums.length, "um")} to cut, ${left} that can't be cut cleanly`, ums.length],
    Pauses: [
      `${count(pauses.length, "pause")} to shorten, ${time(sum(pauses))} less`,
      `${pauses.length}, ${time(sum(pauses))}`,
    ],
    Fades: fades.length ? [`Half are longer than ${typical} s`, `${typical} s`] : ["", ""],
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
    return el("label", { class: "tick" }, box, text);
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
      el("label", { for: id }, text),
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
      kind ? button(`Show ${kind === "um" ? "an um" : "a pause"}`, () => find(kind), { class: "b small" }) : null,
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
      "Cuts you have answered, moved or marked stay as they are. The show remembers these settings for its next episode.",
    ),
    el(
      "div",
      { class: "row" },
      button("Back to the defaults", () => {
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
