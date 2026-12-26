// Writing the edit: what it comes to so far, and where it goes. Nothing is written before this.
import { ask, attempt, button, change, cover, el, say, show, state } from "/app.js";
import { clock } from "/draw.js";
import * as editor from "/editor.js";
import { go, tuner, update } from "/editor.js";
import { done, through, title } from "/pass.js";
import { stateOf } from "/scores.js";

let root = null;
let typed = null; // where to write it, once that was changed by hand

const project = () => state.project;
const cuts = () => project().cuts;

// What is written besides the cuts.
function handing({ session, style }) {
  const marks = [style.mark_cuts && "cuts", style.mark_left && "ums that stay"].filter(Boolean);
  const place = !session ? "in a file of labels" : style.markers_in_files ? "on the clips" : "on the session";
  return (
    (session
      ? style.soften_edges
        ? `Clips start and end ${style.edges.extend} s wider, ${style.edges.fade} s of it faded. `
        : "Clips keep their edges. "
      : "") + (marks.length ? `Markers for ${marks.join(" and ")}, ${place}.` : "Only your own markers.")
  );
}

// The cut copy that is kept beside the session, and how it is doing.
function kept(p, gone, reveal) {
  const copy = editor.copy();
  const follows = state.preferences.follow;
  const name = (path) => path.split(/[\\/]/).pop();
  const outtakes = state.handoff?.outtakes;
  const last = copy?.saved && `Saved ${editor.when(copy.saved)}, ${editor.contents(copy.saved)}.`;
  return [
    el(
      "p",
      { id: "copy", "aria-live": "polite" },
      copy?.error
        ? `The cut copy is not saved: ${copy.error}. Your answers are safe in this app.`
        : copy?.busy
          ? "Writing the cut copy..."
          : !copy?.path
            ? follows
              ? "The cut copy is written after your first answer."
              : "There is no cut copy yet."
            : copy.current
              ? `${last} The cut copy has everything you have answered so far.`
              : `${last || ""} The cut copy does not have your last changes.`,
    ),
    copy?.path ? el("p", { class: "path" }, copy.path) : "",
    copy?.left
      ? el("p", {}, `You changed ${name(copy.left)} yourself, so that one stays as it is and this is another.`)
      : "",
    el(
      "div",
      { class: "row" },
      button("Save now", () => editor.save(), { class: "b go", id: "save-now" }),
      copy?.path ? reveal(copy.path) : "",
      copy?.path ? button("Start another copy", () => editor.save("new_copy")) : "",
      copy?.path && gone
        ? button(gone === 1 ? "Write the outtake" : "Write the outtakes", async () => {
            if (await change("outtakes")) await cover("Writing the outtakes");
            update();
          })
        : "",
    ),
    outtakes ? el("p", { class: "path" }, `Outtakes: ${outtakes}`) : "",
    el(
      "p",
      { class: "soft" },
      "Audition does not notice when it changes: open it again there to see newer answers. Once you save it in Audition it is yours, and the next save here starts another. Your session and recordings are never changed.",
    ),
  ];
}

export function render() {
  if (!root) return;
  editor.at(null);
  editor.where("", "");
  const p = project();
  const auto = cuts().filter((c) => c.auto);
  const mine = cuts().filter((c) => c.decision === "accepted");
  const yes = [...mine, ...auto];
  const no = cuts().filter((c) => c.decision === "rejected").length;
  const open = cuts().length - yes.length - no;
  const undecided = p.parts.filter((part) => part.choice === "open").length;
  const gone = p.parts.filter((part) => part.choice === "cut" || part.choice === "outtake");
  const saved = gone.filter((part) => part.choice === "outtake").length;
  const shorter =
    yes.filter((c) => !c.quiet).reduce((t, c) => t + c.cut.cut_in - c.cut.cut_out, 0) +
    gone.reduce((t, part) => t + part.cut_in - part.cut_out, 0);
  const length = shorter >= 60 ? `${(shorter / 60).toFixed(1)} minutes` : `${shorter.toFixed(1)} seconds`;
  const given = state.handoff;
  const to = el("input", { type: "text", id: "to", value: typed ?? editor.copy()?.suggested ?? p.suggested, "aria-label": "Write to" });
  to.addEventListener("input", () => (typed = to.value));
  const write = button(
    p.session ? "Write the cut copy" : "Write the edited tracks",
    async () => {
      write.disabled = true;
      if (await change("hand_over", to.value.trim()))
        await cover(p.session ? "Writing the cut copy" : "Writing the edited tracks");
      if (state.handoff) typed = null;
      update();
    },
    { class: "b go", id: "write" },
  );
  const choose = button("Choose where", async () => {
    try {
      const path = await ask("pick", { what: p.session ? "save_session" : "save_folder", path: to.value });
      if (path?.length) typed = to.value = path[0];
    } catch {
      to.focus();
      to.select();
    }
  });
  const reveal = (path, text = "Show the file") =>
    button(text, async () => {
      try {
        await ask("reveal", path);
      } catch (error) {
        say(error.status === 404 ? "This only works in the app's own window." : error.message);
      }
    });
  const written = () => [
    el(
      "p",
      { id: "written" },
      `Written: ${given.cuts} cut${given.cuts === 1 ? "" : "s"} and ${given.markers} marker${given.markers === 1 ? "" : "s"}.`,
    ),
    el("p", { class: "path" }, given.path),
    given.outtakes ? el("p", { class: "path" }, `Outtakes: ${given.outtakes}`) : "",
    el(
      "div",
      { class: "row" },
      reveal(given.path),
      button("Open another episode", async () => (await change("close")) && show()),
    ),
  ];
  const HABITS = {
    fade_share: (more) => [`made the fade ${more ? "longer" : "shorter"}`, "Fade length", ""],
    max_fade: (more) => [`made the fade ${more ? "longer" : "shorter"}`, "Longest fade", " s"],
    um_pause: (more) => [`left ${more ? "more" : "less"} time`, "Pause left where an um was", " s"],
    longest_pause: (more) => [`left ${more ? "more" : "less"} time`, "Shortened pauses", " s"],
  };
  const habits = p.habits.map((h) => {
    const [did, name, unit] = HABITS[h.setting](h.to > h.from);
    return el(
      "div",
      { class: "row habit" },
      el(
        "p",
        {},
        `You ${did} on ${h.changed} of ${h.accepted} cuts. ` +
          `${name}: ${h.from.toFixed(2)}${unit} now, ${h.to.toFixed(2)}${unit} would match that.`,
      ),
      button("Use it from now on", async () => (await change("adopt", h.setting)) && update()),
    );
  });
  root.replaceChildren(
    el("h2", {}, `${length[0] === "0" && !yes.length && !gone.length ? "Nothing cut yet" : `${length} shorter`}`),
    el(
      "p",
      {},
      `${mine.length} of ${cuts().length} cuts accepted by you, ${auto.length} automatically, and ${no} rejected` +
        (open ? `. ${open} not answered: those stay in the recording. ` : ". "),
      open ? button("Go on with them", () => go("cuts"), { class: "link" }) : "",
      open && auto.length ? " " : "",
      auto.length
        ? button(
            "Check the automatic ones",
            () => {
              go("cuts");
              through("auto");
            },
            { class: "link" },
          )
        : "",
    ),
    p.parts.length
      ? el(
          "p",
          {},
          `${gone.length} of ${p.parts.length} longer part${p.parts.length === 1 ? "" : "s"} taken out` +
            (saved ? `, ${saved} saved as ${saved === 1 ? "an outtake" : "outtakes"}` : "") +
            (undecided ? `, and ${undecided} not answered. Those stay in the recording. ` : "."),
          undecided ? button("Go on with them", () => go("parts"), { class: "link" }) : "",
        )
      : "",
    p.session
      ? el(
          "label",
          { class: "tick" },
          el("input", {
            type: "checkbox",
            id: "follow",
            checked: state.preferences.follow,
            onchange: async (e) => {
              const kept = await attempt(() => ask("preferences", { ...state.preferences, follow: e.target.checked }));
              if (kept) state.preferences = kept;
              update();
            },
          }),
          "Keep a cut copy up to date with every answer",
        )
      : "",
    ...(p.session ? kept(p, saved, reveal) : []),
    p.session ? el("h3", {}, "Or write one under another name") : "",
    ...(given?.path
      ? written()
      : [
          el(
            "p",
            { class: "soft" },
            p.session
              ? "A session of its own, that does not change with later answers."
              : "Writes one new WAV for each track, all the same length. Your recordings are never changed. You can go on here afterwards and write another.",
          ),
          el("div", { class: "row" }, to, choose, write),
        ]),
    el(
      "div",
      { class: "row" },
      el("p", { class: "soft" }, handing(p)),
      button("Change that", () => {
        editor.settings(true);
        tuner.written();
      }),
    ),
    ...habits,
    el(
      "ul",
      {},
      ...cuts().map((c) =>
        el(
          "li",
          {},
          button(
            `${clock(c.cut.cut_out)} ${title(c)}, ${done[stateOf(c)]}${c.marker !== null ? ", marked" : ""}`,
            () => go("cuts", c.id, true),
            { class: "" },
          ),
        ),
      ),
    ),
  );
}

export function start(bench) {
  root = el("section", { id: "write-up", class: "panel done" });
  bench.replaceChildren(root);
}
export function stop() {
  root = null;
}
export function forget() {
  typed = null;
}
export const pick = () => {};
export const quiet = () => {};
export const redraw = () => {};
