// Says once what the app does by itself, the first time that it does. A tip never stops what plays
// or takes the keys, and stays until it is closed.
import { ask, attempt, button, el, state } from "/app.js";

const TIPS = {
  twice: ["New cuts play twice", "First as recorded, then with the cut made. Cuts you have heard play once."],
  slow: ["Cuts play at 1x", "Your speed returns after each cut."],
  close: ["Close cuts play together", "All of them as recorded, then all of them cut."],
  over: ["This cut starts over", "It counts as heard once you have heard it cut."],
  auto: ["Auto-accepted cuts are played too", "They count as unheard until you have heard them cut."],
  changed: ["A changed cut is unheard again", "J finds it."],
  away: ["The tracks stay where you put them", "F goes back to the playhead."],
  gaps: ["Hatched parts are silent", "Your session has nothing there, or it is muted."],
  spot: ["Markers go where you click", "M puts one at this moment, on this speaker."],
};

let waiting = [];
let node = null;

const seen = () => state.preferences.tips;

// One can come right after another, so they are not kept by what the app answers.
let saving = Promise.resolve();
function keep(tips) {
  state.preferences = { ...state.preferences, tips };
  saving = saving.then(() => attempt(() => ask("preferences", state.preferences)));
  return saving;
}

function show() {
  node?.remove();
  node = null;
  const [name] = waiting;
  if (!name) return;
  const [title, text] = TIPS[name];
  const close = button("Got it", () => {
    waiting.shift();
    show();
  }, { class: "b small", tabindex: -1, onmousedown: (e) => e.preventDefault() });
  node = el("aside", { id: "tip", role: "status" }, el("b", {}, title), el("p", {}, text), close);
  document.body.append(node);
}

// The first time that something happens.
export function tip(name) {
  if (seen().includes(name) || waiting.includes(name)) return;
  waiting.push(name);
  keep([...seen(), name]);
  if (waiting.length === 1) show();
}

// When the tab that they are about is left.
export function clear() {
  waiting = [];
  show();
}

export const again = () => button("Show tips again", () => keep([]), { class: "b small", id: "tips" });
