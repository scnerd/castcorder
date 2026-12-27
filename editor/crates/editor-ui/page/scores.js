// How all cuts score, as a dot for each, and the line from which they are accepted unheard (F3).
import { button, change, el, state } from "/app.js";
import { drawDots } from "/draw.js";
import { once, update } from "/editor.js";

const KINDS = { um: ["Ums", "um"], pause: ["Pauses", "pause"], noise: ["Sounds", "sound", "removed"] };
const SOUNDS = { accepted: "Removed by you", auto: "Removed automatically", rejected: "Kept", open: "To go" };
const STATES = {
  accepted: "Accepted by you",
  auto: "Accepted automatically",
  rejected: "Rejected",
  open: "To go",
};

// What has become of a cut. One above the line is accepted for as long as the line is there.
export const stateOf = (c) => (c.auto ? "auto" : c.decision);

// Whether its score says how it would be answered. A silenced um has none that does.
export const isScored = (c) => !c.quiet || c.kind === "noise";

const all = () => state.project.cuts;
const percent = (score) => Math.round(score * 100);

// Most scores are close to one end, so they are laid out by their odds, which spreads both ends.
const odds = (score) => Math.log(score / (1 - score));
const score = (x) => 1 / (1 + Math.exp(-x));
function range(cuts) {
  const found = cuts.map((c) => odds(c.score));
  const [lo, hi] = [Math.min(...found), Math.max(...found)];
  const more = Math.max(0.3, (2 - (hi - lo)) / 2);
  return { from: lo - more, to: hi + more, highest: hi };
}

let wanted = null; // the line that is still to be sent, only ever the last one
function line(kind, score) {
  const waiting = wanted !== null;
  wanted = { kind, score };
  if (waiting) return;
  once(async () => {
    const line = wanted;
    wanted = null;
    await change("line", line);
    update();
  });
}

// One kind's dots with its line. `place` tells which cut is on screen and `pick(id)` goes to one.
function plot(kind, place, pick) {
  const [name, one, gone = "accepted"] = KINDS[kind];
  const states = kind === "noise" ? SOUNDS : STATES;
  const text = el("p", { class: "impact", "aria-live": "polite" });
  const hint = el("p", { class: "soft" });
  let sliding = false;
  let spots = []; // where each dot was drawn: {x, y, id}
  const cuts = () => all().filter((c) => c.kind === kind && isScored(c));
  const slider = el("input", {
    type: "range",
    step: 0.01,
    "aria-label": `${kind === "noise" ? "Remove" : "Accept"} ${name.toLowerCase()} automatically from this score`,
    oninput: () => {
      sliding = true;
      const x = slider.valueAsNumber;
      line(kind, x > range(cuts()).highest ? null : score(x));
    },
    onchange: () => (sliding = false),
  });
  const near = (e) => {
    const box = dots.getBoundingClientRect();
    const far = (s) => Math.hypot(s.x - (e.clientX - box.left), s.y - (e.clientY - box.top));
    const [first] = [...spots].sort((a, b) => far(a) - far(b));
    return first && far(first) < 12 ? cuts().find((c) => c.id === first.id) : null;
  };
  const dots = el("canvas", {
    role: "img",
    onclick: (e) => {
      const cut = near(e);
      if (cut) pick(cut.id);
    },
    onpointermove: (e) => {
      const cut = near(e);
      dots.style.cursor = cut ? "pointer" : "default";
      dots.title = cut ? `Score ${percent(cut.score)}: ${states[stateOf(cut)].toLowerCase()}` : "";
    },
  });
  const node = el(
    "div",
    { class: "plot", "data-kind": kind },
    el("div", { class: "row" }, text, hint),
    dots,
    slider,
  );

  function draw() {
    const shown = cuts();
    if (!shown.length || !dots.isConnected) return;
    const { from, to } = range(shown);
    const { line: at, trusted } = state.project.auto[kind];
    spots = drawDots(dots, {
      dots: shown.map((c) => ({ id: c.id, at: odds(c.score), state: stateOf(c), now: c.id === place() })),
      from,
      to,
      line: at === null ? null : odds(at),
      trusted: trusted && odds(trusted.score),
      ticks: [1, 5, 20, 50, 70, 80, 90, 95, 98, 99].map((p) => [odds(p / 100), String(p)]),
    });
  }

  function sync() {
    const shown = cuts();
    node.hidden = !shown.length;
    if (!shown.length) return;
    const { from, to } = range(shown);
    const { line: at, trusted, missing } = state.project.auto[kind];
    const auto = shown.filter((c) => c.auto).length;
    const no = shown.filter((c) => c.decision === "rejected" && c.score >= at).length;
    if (!sliding) {
      slider.min = from;
      slider.max = to;
      slider.value = at === null ? to : odds(at);
    }
    slider.setAttribute("aria-valuetext", at === null ? "none" : `${percent(at)} or more`);
    text.textContent =
      at === null
        ? `${name}: none auto-${gone}`
        : `${name}: ${auto} of ${shown.length} auto-${gone}, score ${percent(at)} or more`;
    hint.replaceChildren();
    if (at !== null && no) hint.append(`You ${kind === "noise" ? "kept" : "rejected"} ${no} above it. `);
    if (trusted) {
      const { heard, rejected, wrong } = trusted;
      hint.append(
        el(
          "span",
          { title: `You ${gone} ${heard - rejected} of the ${heard} you heard above it. With 95% confidence, at most ${(wrong * 100).toFixed(1)}% are wrong.` },
          `Suggested: ${percent(trusted.score)}`,
        ),
        " ",
      );
      if (at !== trusted.score)
        hint.append(button("Use", () => line(kind, trusted.score), { class: "link" }));
    } else if (missing <= shown.filter((c) => c.decision === "open").length)
      hint.append(`${missing} more to ${kind === "noise" ? "remove" : "accept"} before a line is suggested.`);
    const count = (is) => shown.filter((c) => stateOf(c) === is).length;
    dots.setAttribute(
      "aria-label",
      `Each ${one} by its score. ` +
        Object.entries(states).map(([is, what]) => `${what}: ${count(is)}`).join(", "),
    );
    draw();
  }
  return { node, sync, draw };
}

// The panel for some `kinds`. `place()` is the cut on screen, `pick(id)` goes to one, `through(state)` goes through
// all of a state, `walking()` says which state that is, `fold(open)` folds it or not, and
// `strict(share)` which share of wrong ones a suggested line may let in.
export function panel({ kinds, place, pick, through, walking, fold, strict }) {
  const mine = () => all().filter((c) => kinds.includes(c.kind));
  const plots = kinds.map((kind) => plot(kind, place, pick));
  const legend = Object.entries(kinds.includes("noise") ? SOUNDS : STATES).map(([is, what]) =>
    button(what, () => through(is), { class: `state ${is}`, title: "Go through these" }),
  );
  const crossing = el("p", { class: "soft" });
  const wrong = el(
    "select",
    { onchange: () => strict(+wrong.value) },
    ...[0.05, 0.02, 0.01].map((share) =>
      el("option", { value: share, selected: state.preferences.wrong === share }, `${share * 100}%`),
    ),
  );
  const plotted = el("div", { class: "plots" }, ...plots.map((p) => p.node));
  const unfold = button("Scores", () => fold(!state.preferences.scores), { class: "fold" });
  const node = el(
    "section",
    { id: "scores", class: "panel", "aria-label": "Scores and automatic cuts" },
    el(
      "div",
      { class: "row" },
      unfold,
      el("div", { class: "row", role: "group", "aria-label": "Go through" }, ...legend),
      el("label", { class: "row strict", title: "How many wrong cuts the suggested line may let through" }, "Allow", wrong, "wrong"),
    ),
    crossing,
    plotted,
  );
  // A click leaves the keys to the cuts, as elsewhere.
  node.addEventListener("click", (e) => e.detail && e.target.closest("button")?.blur());
  const draw = () => plots.forEach((p) => p.draw());
  return {
    node,
    draw,
    sync() {
      node.hidden = !mine().length;
      plotted.hidden = !state.preferences.scores;
      unfold.setAttribute("aria-expanded", String(state.preferences.scores));
      plots.forEach((p) => p.sync());
      Object.keys(STATES).forEach((is, i) => {
        legend[i].disabled = !mine().some((c) => stateOf(c) === is);
        legend[i].setAttribute("aria-pressed", String(walking() === is));
      });
      const [more, fewer] = state.project.auto.crossing;
      crossing.replaceChildren();
      if (!more && !fewer) return;
      const said = [more && `${more} more would be accepted`, fewer && `${fewer} would no longer be`];
      crossing.append(
        `Updated scores are available: ${said.filter(Boolean).join(" and ")}. `,
        button("Update the scores", () => once(async () => (await change("rescore")) && update()), {
          class: "link",
        }),
      );
    },
  };
}
