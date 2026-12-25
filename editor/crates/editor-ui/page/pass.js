// The fast pass: hear each cut before and after, move its edges, accept or reject.
import { ask, attempt, button, change, cover, el, episode, say, show, state } from "/app.js";
import { panel } from "/tune.js";
import { clock, drawAfter, drawBefore, drawOver, grab, layout, readColours } from "/draw.js";

let root = null; // the page while a pass is on it
let at = null; // the id of the cut on screen, or null at the end
let started = false; // sound needs a first click
let drag = null; // {part, cut} while an edge is dragged
let peaks = [];
let context = null;
let playing = null; // {which, source, begun, from, map}
let turn = 0; // counts plays, so an old one cannot go on
const pieces = new Map(); // what is loaded around each cut
let tuner = null; // the settings beside the timeline
let tuned = null; // whether they are shown, once that is known

const $ = (id) => root?.querySelector(`#${id}`);
const project = () => state.project;
const likes = () => state.preferences;
const cuts = () => project().cuts;
const cur = () => cuts().find((c) => c.id === at);
const tracks = () =>
  project()
    .tracks.map((t, index) => ({ ...t, index, colour: index % 6 }))
    .filter((t) => t.kind !== "music");
const percent = (c) => Math.round(c.score * 100);

// ---- which cut is next

function queue() {
  const open = cuts().filter((c) => c.decision === "open");
  if (likes().order === "sure") open.sort((a, b) => b.score - a.score);
  if (likes().order === "unsure")
    open.sort((a, b) => Math.abs(a.score - 0.5) - Math.abs(b.score - 0.5));
  return open;
}

function next() {
  const open = queue();
  const now = cur();
  const later =
    likes().order === "episode" && now
      ? open.find((c) => c.cut.cut_out > now.cut.cut_out)
      : undefined;
  at = (later || open[0])?.id ?? null;
}

// ---- the sound around a cut

const view = (c) => {
  const beside = likes().around + 0.35;
  return [
    Math.max(0, Math.min(c.was.cut_out - beside, c.gap[0] - 0.25)),
    Math.min(project().length, Math.max(c.was.cut_in + beside, c.gap[1] + 0.25)),
  ];
};

function load(c) {
  const [from, to] = view(c);
  // While the settings change, a cut moves a little and what is loaded still covers it.
  const beside = likes().around;
  for (const [key, piece] of pieces) {
    if (!key.startsWith(`${c.id} `) || !piece.ready || piece.beside !== beside) continue;
    if (piece.from <= Math.max(0, c.cut.cut_out - beside) && piece.to >= Math.min(project().length, c.cut.cut_in + beside))
      return piece;
  }
  const key = `${c.id} ${from} ${to}`;
  if (!pieces.has(key)) {
    const piece = { from, to, beside, ready: false, audio: {}, words: [], breaths: [] };
    // Dragging can bring in a little more than is shown.
    piece.start = Math.max(0, from - 1);
    piece.loading = (async () => {
      const [around, ...sound] = await Promise.all([
        ask("around", { from, to }),
        ...tracks().map((t) => ask("audio", { track: t.index, from: piece.start, to: to + 1 })),
      ]);
      Object.assign(piece, around);
      tracks().forEach((t, i) => (piece.audio[t.index] = new Float32Array(sound[i])));
      piece.ready = true;
    })();
    piece.loading.catch(() => pieces.delete(key));
    pieces.set(key, piece);
    if (pieces.size > 8) pieces.delete(pieces.keys().next().value);
  }
  return pieces.get(key);
}

const empty = new Float32Array(1);
function take(piece, track, from, to) {
  const all = piece.audio[track];
  if (!all) return empty;
  const rate = project().rate;
  const a = Math.max(0, Math.round((from - piece.start) * rate));
  return all.subarray(a, Math.max(a, Math.round((to - piece.start) * rate)));
}

// The track as it will sound, from `from` to `to` in the time of the cut episode.
function edited(piece, cut, track, from, to) {
  const rate = project().rate;
  const half = cut.fade / 2;
  const gone = cut.cut_in - cut.cut_out;
  const out = new Float32Array(Math.max(1, Math.round((to - from) * rate)));
  const before = take(piece, track, from, cut.cut_out + half);
  const start = Math.max(0, Math.round((cut.cut_out - half - from) * rate));
  const after = take(piece, track, from + start / rate + gone, to + gone);
  const fade = Math.max(1, Math.round(cut.fade * rate));
  for (let i = 0; i < out.length; i++) {
    const q = Math.min(1, Math.max(0, (i - start + 0.5) / fade));
    let sample = 0;
    if (q < 1) sample += (before[i] || 0) * Math.cos((q * Math.PI) / 2);
    if (i >= start) sample += (after[i - start] || 0) * Math.sin((q * Math.PI) / 2);
    out[i] = sample;
  }
  return out;
}

function stopSound() {
  turn++;
  if (playing) {
    playing.source.onended = null;
    playing.source.stop();
  }
  playing = null;
}

async function play(only) {
  const c = cur();
  if (!c || !started) return;
  stopSound();
  const mine = turn;
  const piece = load(c);
  if (!piece.ready) await attempt(() => piece.loading);
  if (mine !== turn || !piece.ready || cur()?.id !== c.id) return;
  const rate = project().rate;
  context ??= new AudioContext({ sampleRate: rate });
  if (context.sampleRate !== rate) {
    context.close();
    context = new AudioContext({ sampleRate: rate });
  }
  if (context.state === "suspended") await context.resume();
  const both = likes().play_before ? ["before", "after"] : ["after"];
  for (const which of only ? [only] : both) {
    if (mine !== turn) return;
    const cut = drag?.cut || cur().cut;
    const from = Math.max(piece.from, cut.cut_out - likes().around);
    const gone = cut.cut_in - cut.cut_out;
    const to = Math.min(piece.to, cut.cut_in + likes().around) - (which === "after" ? gone : 0);
    const parts = tracks().map((t) =>
      which === "after" ? edited(piece, cut, t.index, from, to) : take(piece, t.index, from, to),
    );
    const mix = context.createBuffer(1, Math.max(...parts.map((p) => p.length), 1), rate);
    const data = mix.getChannelData(0);
    for (const part of parts) for (let i = 0; i < part.length; i++) data[i] += part[i];
    // A few milliseconds in and out, so starting and stopping makes no click of its own.
    const soft = Math.min(Math.round(rate * 0.005), data.length >> 1);
    for (let i = 0; i < soft; i++) {
      data[i] *= i / soft;
      data[data.length - 1 - i] *= i / soft;
    }
    const source = context.createBufferSource();
    source.buffer = mix;
    source.connect(context.destination);
    playing = { which, source, begun: context.currentTime, from };
    root.querySelector("#l1").classList.toggle("on", which === "before");
    root.querySelector("#l2").classList.toggle("on", which === "after");
    requestAnimationFrame(tick);
    await new Promise((done) => {
      source.onended = done;
      source.start();
    });
    if (mine !== turn) return;
    playing = null;
    lights();
    draw();
    if (which === "before" && !only) await new Promise((done) => setTimeout(done, 250));
  }
}

function lights() {
  for (const id of ["l1", "l2"]) $(id)?.classList.remove("on");
}

const head = () => (playing ? playing.from + context.currentTime - playing.begun : null);
function tick() {
  if (!playing || !root) return;
  draw();
  requestAnimationFrame(tick);
}

// ---- the settings

let wanted = null; // settings that are still to be sent, only ever the last ones
let taken = null; // the cut on screen when a slider was taken

function tune(style) {
  stopSound();
  taken ??= JSON.stringify([at, cur()?.cut]);
  if (!started) {
    started = true;
    $("begin").hidden = true;
  }
  const waiting = wanted !== null;
  wanted = structuredClone(style);
  if (waiting) return;
  once(async () => {
    const was = cur();
    const style = wanted;
    wanted = null;
    await change("tune", style);
    if (!root) return;
    const now = cur();
    tuner.say(now && now.decision !== "open" ? `You ${now.decision} this cut, so it stays as it is.` : "");
    // Unless the person went elsewhere meanwhile.
    if (was && !now && at === was.id) {
      const far = (c) => Math.abs(c.cut.cut_out - was.cut.cut_out);
      at = [...cuts()].sort((a, b) => far(a) - far(b))[0]?.id ?? null;
      if (at !== null) tuner.say("The cut you were at is not proposed any more. This is the nearest one.");
    }
    render(false);
  });
}

// The slider was let go: the cut on screen is played if it changed, as after a drag.
const rest = () =>
  once(async () => {
    const changed = taken !== JSON.stringify([at, cur()?.cut]);
    taken = null;
    if (root && changed && cur() && likes().play_after_drag) play("after");
  });

function find(kind) {
  const of = cuts().filter((c) => (c.kind === "um") === (kind === "um"));
  const near = cur()?.cut.cut_out ?? 0;
  const to =
    of.find((c) => c.decision === "open" && c.cut.cut_out > near) ||
    of.find((c) => c.decision === "open") ||
    of[0];
  if (!to) return say(`No ${kind} is proposed with these settings.`);
  at = to.id;
  tuner.say("");
  render(started);
}

function showSettings(on) {
  tuned = on;
  tuner.node.hidden = !on;
  $("desk").classList.toggle("tuned", on);
  $("settings").setAttribute("aria-expanded", String(on));
}

// ---- pictures

function picture() {
  const c = cur();
  const piece = load(c);
  const cut = drag?.cut || c.cut;
  const gone = Math.min(c.gap[1], cut.cut_in) - Math.max(c.gap[0], cut.cut_out);
  return {
    from: piece.from,
    to: piece.to,
    tracks: tracks(),
    about: tracks()
      .filter((t) => t.name === c.who || c.also.includes(t.name))
      .map((t) => t.index),
    tape: likes().tape,
    cut,
    gap: c.gap,
    left: c.gap[1] - c.gap[0] - Math.max(0, gone),
    breaths: piece.breaths,
    take: (...a) => take(piece, ...a),
    edited: (track, from, to) => edited(piece, cut, track, from, to),
    playing: playing?.which,
    head: head(),
  };
}

let drawing = false;
function draw() {
  if (drawing || !root || !cur()) return;
  drawing = true;
  requestAnimationFrame(() => {
    drawing = false;
    if (!root || !cur()) return;
    const v = picture();
    drawBefore($("wave"), v);
    drawAfter($("res"), v);
    $("clock").textContent = clock(v.head ?? v.cut.cut_out);
    meters(v);
  });
}

function meters(v) {
  for (const [id, which] of [
    ["l1", "before"],
    ["l2", "after"],
  ])
    $(id)
      .querySelectorAll("i")
      .forEach((meter, i) => {
        let top = 0;
        if (v.playing === which) {
          const gone = which === "after" && v.head > v.cut.cut_out ? v.cut.cut_in - v.cut.cut_out : 0;
          const part = v.take(v.tracks[i].index, v.head + gone - 0.03, v.head + gone + 0.02);
          for (const s of part) top = Math.max(top, Math.abs(s));
        }
        meter.style.setProperty("--v", Math.min(1, Math.sqrt(top) * 1.15));
      });
}

function heads() {
  if (!cur()) return;
  const v = picture();
  for (const [id, name, main] of [
    ["l1", "Before", true],
    ["l2", "After", false],
  ]) {
    const { top, rows } = layout(main, v);
    const title = el("b", {}, name);
    title.style.height = `${top}px`;
    $(id).firstElementChild.replaceChildren(
      title,
      ...rows.map(({ h, track }) => {
        const row = el("div", {}, el("span", { title: track.name }, track.name), el("i"));
        row.style.height = `${h + 6}px`;
        row.style.setProperty("--c", `var(--t${track.colour})`);
        return row;
      }),
    );
  }
}

function drawWhole() {
  if (!root) return;
  drawOver($("over"), { peaks, tracks: tracks(), length: project().length, cuts: cuts(), at });
}

// ---- words

const kind = (c) => (c.kind === "um" ? "um" : "pause");
const who = (c) => [c.who, ...c.also].filter(Boolean).join(" and ");
const title = (c) => (c.kind === "um" ? `${who(c)}, um` : "Pause");
const done = { accepted: "accepted", rejected: "rejected", open: "not answered" };

function said(c) {
  const box = $("said");
  const piece = load(c);
  if (!piece.ready) {
    box.textContent = "...";
    return;
  }
  box.replaceChildren();
  let last = null;
  let marked = false;
  const mark = () => {
    if (marked) return;
    marked = true;
    const seconds = (c.gap[1] - c.gap[0]).toFixed(1);
    box.append(el("mark", {}, `${seconds} s pause`), " ");
  };
  for (const [track, text, a, b] of piece.words) {
    const middle = (a + b) / 2;
    const inside = middle > c.was.cut_out && middle < c.was.cut_in;
    if (kind(c) === "pause" && middle > c.gap[1]) mark();
    if (track !== last) box.append(el("b", {}, `${project().tracks[track].name}: `));
    last = track;
    box.append(inside && kind(c) === "um" ? el("mark", {}, text) : text, " ");
  }
  if (kind(c) === "pause") mark();
}

function judge(c) {
  const box = $("score");
  $("check").textContent = c.takes_sound
    ? "Takes out a sound that may be a word."
    : c.unsure
      ? "The transcript is not sure this is an um."
      : "";
  if (c.decision !== "open") {
    box.textContent = `${c.unheard ? "Answered unheard: " : "You "}${done[c.decision]}${c.unheard ? "" : " this one"}. Answering again changes it.`;
    return;
  }
  const like = cuts().filter((o) => o.decision !== "open" && !o.unheard && o.score >= c.score);
  const yes = like.filter((o) => o.decision === "accepted").length;
  box.textContent =
    `Score ${percent(c)}.` +
    (like.length
      ? ` You accepted ${yes} of the ${like.length} you heard that scored this or higher.`
      : "");
}

function numbers() {
  const { cut_out, cut_in, fade } = drag?.cut || cur().cut;
  for (const [id, value] of [
    ["nout", cut_out],
    ["nback", cut_in],
    ["nfade", fade],
  ])
    if (document.activeElement !== $(id)) $(id).value = value.toFixed(2);
  $("takes").textContent = `Takes out ${(cut_in - cut_out).toFixed(2)} s`;
}

function offer() {
  const o = project().offer;
  const box = $("offer");
  box.hidden = !o || !likes().offers || declined === o.kind + o.answers || !at;
  if (box.hidden) return;
  const accept = o.decision === "accepted";
  const score = Math.round(o.score * 100);
  const n = o.ids.length;
  const them = n === 1 ? "it" : `those ${n}`;
  box.replaceChildren(
    el(
      "p",
      {},
      `You ${o.decision} all ${o.answers} ${o.kind}s you heard scoring ${score} or ${accept ? "more" : "less"}. ` +
        `The ${n === 1 ? "" : `${n} `}clearest still to come score${n === 1 ? "s" : ""} that ${accept ? "high" : "low"} too.`,
    ),
    button(
      `${accept ? "Accept" : "Reject"} ${them} unheard`,
      async () => {
        const wanted = { ids: o.ids, decision: o.decision, unheard: true };
        if (await change("answer", wanted)) step();
      },
      { class: "b go", id: "yes" },
    ),
    button("Keep playing every cut", () => {
      declined = o.kind + o.answers;
      offer();
    }),
  );
}
let declined = "";

// ---- doing things

function step() {
  if (cur()?.decision !== "open") next();
  render(true);
}

// One thing at a time, in the order it was asked for. What was meant for a cut is dropped if
// another one has come up since: nobody has seen that one yet.
let line = Promise.resolve();
const once = (work) => (line = line.then(work, work));
function here(work) {
  const meant = at;
  return once(async () => {
    const c = cur();
    if (c && c.id === meant) await work(c);
  });
}

const answer = (decision) =>
  here(async (c) => {
    if (!started) return;
    stopSound();
    if (await change("answer", { ids: [c.id], decision })) {
      next();
      render(true);
    }
  });

const move = (cut, replay = true) =>
  here(async (c) => {
    const ok = await change("adjust", { id: c.id, ...cut });
    drag = null;
    render(false);
    if (ok && replay && likes().play_after_drag) play("after");
  });

const mark = (text) =>
  here(async (c) => {
    const marker = text === undefined ? (c.marker === null ? "" : null) : text;
    if (await change("mark", { id: c.id, marker })) render(false);
  });

const undo = () =>
  once(async () => {
    stopSound();
    const before = new Map(cuts().map((c) => [c.id, JSON.stringify(c)]));
    if (!(await change("undo"))) return;
    const back = cuts()?.find((c) => {
      const was = JSON.parse(before.get(c.id) || "null");
      const now = [c.cut, c.decision, c.marker];
      return JSON.stringify(now) !== JSON.stringify(was && [was.cut, was.decision, was.marker]);
    });
    if (back) at = back.id;
    render(true);
  });

function go(by) {
  const all = cuts();
  const i = at === null ? all.length : all.findIndex((c) => c.id === at);
  const to = all[i + by];
  if (!to) return;
  at = to.id;
  render(true);
}

async function like(name, value) {
  const kept = await attempt(() => ask("preferences", { ...likes(), [name]: value }));
  if (kept) state.preferences = kept;
  if (name === "theme") {
    document.documentElement.dataset.theme = value;
    readColours();
  }
  render(false);
}

// ---- the end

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

function finish() {
  const p = project();
  const yes = cuts().filter((c) => c.decision === "accepted");
  const open = cuts().filter((c) => c.decision === "open").length;
  const gone = p.parts.filter((part) => part.choice === "cut" || part.choice === "outtake");
  const saved = gone.filter((part) => part.choice === "outtake").length;
  const shorter =
    yes.reduce((t, c) => t + c.cut.cut_in - c.cut.cut_out, 0) +
    gone.reduce((t, part) => t + part.cut_in - part.cut_out, 0);
  const length = shorter >= 60 ? `${(shorter / 60).toFixed(1)} minutes` : `${shorter.toFixed(1)} seconds`;
  const given = state.handoff;
  const to = el("input", { type: "text", id: "to", value: p.suggested, "aria-label": "Write to" });
  const write = button(
    p.session ? "Write the cut copy" : "Write the edited tracks",
    async () => {
      write.disabled = true;
      if (await change("hand_over", to.value.trim()))
        await cover(p.session ? "Writing the cut copy" : "Writing the edited tracks");
      render(false);
    },
    { class: "b go", id: "write" },
  );
  const choose = button("Choose where", async () => {
    try {
      const path = await ask("pick", { what: p.session ? "save_session" : "save_folder", path: to.value });
      if (path?.length) to.value = path[0];
    } catch {
      to.focus();
      to.select();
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
      button("Show the file", async () => {
        try {
          await ask("reveal", given.path);
        } catch (error) {
          say(error.status === 404 ? "This only works in the app's own window." : error.message);
        }
      }),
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
      button("Use it from now on", async () => (await change("adopt", h.setting)) && render(false)),
    );
  });
  $("done").replaceChildren(
    el("h2", {}, `${length[0] === "0" && !yes.length && !gone.length ? "Nothing cut yet" : `${length} shorter`}`),
    el(
      "p",
      {},
      `${yes.length} of ${cuts().length} cuts accepted` +
        (open ? `, and ${open} not answered. Those stay in the recording.` : "."),
    ),
    p.parts.length
      ? el(
          "p",
          {},
          `${gone.length} of ${p.parts.length} longer part${p.parts.length === 1 ? "" : "s"} taken out` +
            (saved ? `, ${saved} saved as ${saved === 1 ? "an outtake" : "outtakes"}.` : "."),
        )
      : "",
    ...(given
      ? written()
      : [
          el(
            "p",
            { class: "soft" },
            p.session
              ? "Writes a new session beside the old one, which stays as it is."
              : "Writes one new WAV for each track, all the same length.",
          ),
          el("div", { class: "row" }, to, choose, write),
          el(
            "div",
            { class: "row" },
            el("p", { class: "soft" }, handing(p)),
            button("Change that", () => {
              showSettings(true);
              tuner.written();
            }),
          ),
        ]),
    ...habits,
    el(
      "ul",
      {},
      ...cuts().map((c) =>
        el(
          "li",
          {},
          button(
            `${clock(c.cut.cut_out)} ${title(c)}, ${done[c.decision]}${c.marker !== null ? ", marked" : ""}`,
            () => {
              at = c.id;
              render(true);
              scrollTo(0, 0);
            },
            { class: "" },
          ),
        ),
      ),
    ),
  );
}

// ---- putting it on the page

function render(autoplay) {
  if (!root) return;
  if (!project()?.cuts) return show();
  const c = cur();
  stopSound();
  lights();
  const count = (d) => cuts().filter((x) => x.decision === d).length;
  $("tally").textContent =
    `${count("accepted")} accepted, ${count("rejected")} rejected, ${count("open")} to go`;
  $("work").hidden = !c;
  $("done").hidden = Boolean(c);
  for (const id of ["again", "mark", "rej", "acc"]) $(id).disabled = !c || !started;
  $("undo").disabled = !state.undo;
  $("end").hidden = !c;
  $("clock").hidden = !c;
  $("longer").textContent = `Longer parts${project().parts.length ? ` (${project().parts.length})` : ""}`;
  tuner.sync(state, wanted !== null);
  drawWhole();
  offer();
  if (!c) {
    $("where").textContent = "";
    finish();
    return;
  }
  const place = cuts().findIndex((x) => x.id === at) + 1;
  $("where").textContent = `Cut ${place} of ${cuts().length}: ${title(c)}`;
  $("mark").setAttribute("aria-pressed", String(c.marker !== null));
  $("note").hidden = c.marker === null;
  if (document.activeElement !== $("note")) $("note").value = c.marker || "";
  numbers();
  judge(c);
  said(c);
  heads();
  draw();
  const piece = load(c);
  if (!piece.ready)
    attempt(async () => {
      await piece.loading;
      if (cur()?.id !== c.id || !root) return;
      said(c);
      draw();
    });
  const soon = queue().find((x) => x.id !== c.id && x.cut.cut_out > c.cut.cut_out);
  if (soon) load(soon);
  if (autoplay) play();
}

const choice = (name, text, options) =>
  el(
    "label",
    {},
    text,
    el(
      "select",
      { name, onchange: (e) => like(name, typeof likes()[name] === "number" ? +e.target.value : e.target.value) },
      ...options.map(([value, label]) =>
        el("option", { value, selected: String(likes()[name]) === String(value) }, label),
      ),
    ),
  );
const toggle = (name, text) =>
  el(
    "label",
    { class: "tick" },
    el("input", { type: "checkbox", name, checked: likes()[name], onchange: (e) => like(name, e.target.checked) }),
    text,
  );

function build() {
  const key = (name, text, hint, act, more) =>
    button("", act, { id: name, ...more }).appendChild(el("span", {}, text, el("small", {}, hint)))
      .parentElement;
  const field = (id, text, part) => [
    el("label", { for: id }, text),
    el("input", {
      id,
      type: "number",
      step: 0.01,
      min: 0,
      onchange: (e) => {
        const value = e.target.valueAsNumber;
        if (Number.isFinite(value)) move({ ...cur().cut, [part]: value });
        else numbers();
      },
    }),
  ];
  return el(
    "div",
    { id: "pass", style: "display:contents" },
    el(
      "header",
      { id: "head", class: "panel" },
      el("h1", {}, project().name),
      el("p", { id: "clock" }),
      el("p", { id: "where" }),
      el("p", { id: "tally", "aria-live": "polite" }),
      button("", () => show("parts"), { id: "longer" }),
      button("Settings", () => showSettings(!tuned), { id: "settings", "aria-controls": "tune" }),
      button("Finish", () => {
        at = null;
        render(false);
      }, { id: "end" }),
      button("Close", async () => (await change("close")) && show()),
    ),
    el("canvas", {
      id: "over",
      role: "img",
      "aria-label": "The whole episode, with a mark for each cut. Click to go to the nearest one.",
    }),
    el(
      "div",
      { id: "desk" },
      el(
        "div",
        { id: "bench" },
        el(
          "main",
          { id: "work" },
          el(
            "div",
            { id: "stage", class: "panel" },
            el(
              "div",
              { class: "lane", id: "l1" },
              el("div", { class: "heads" }),
              el("canvas", {
                id: "wave",
                role: "img",
                "aria-label":
                  "The tracks as recorded. Drag the cut-out, cut-in and fade handles, or use the number fields.",
              }),
            ),
            el(
              "div",
              { class: "lane", id: "l2" },
              el("div", { class: "heads" }),
              el("canvas", { id: "res", role: "img", "aria-label": "The tracks as cut" }),
            ),
            el(
              "div",
              { id: "begin", hidden: started },
              button(
                "Start the pass",
                () => {
                  started = true;
                  $("begin").hidden = true;
                  document.activeElement?.blur();
                  render(true);
                },
                { class: "b go" },
              ),
            ),
          ),
          el(
            "aside",
            { id: "side", class: "panel" },
            el("p", { id: "said" }),
            el("p", { id: "check" }),
            el("p", { id: "score" }),
            el(
              "div",
              { id: "nums" },
              ...field("nout", "Cut out", "cut_out"),
              ...field("nback", "Cut in", "cut_in"),
              ...field("nfade", "Fade", "fade"),
              el("span", { id: "takes" }),
              button("Reset", () => move({ ...cur().was }), { id: "reset" }),
            ),
            el("input", {
              id: "note",
              type: "text",
              hidden: true,
              placeholder: "Note on the marker (optional)",
              "aria-label": "Note on the marker",
              onchange: (e) => mark(e.target.value.trim()),
            }),
          ),
        ),
        el("section", { id: "done", class: "panel", hidden: true }),
        el(
          "details",
          { id: "likes", class: "panel" },
          el("summary", {}, "How the pass plays"),
          el(
            "div",
            {},
            choice("around", "Seconds around each cut", [1, 1.5, 2, 3].map((n) => [n, `${n} s`])),
            choice("order", "Order", [
              ["episode", "Episode order"],
              ["sure", "Highest score first"],
              ["unsure", "Least sure first"],
            ]),
            choice("theme", "Colours", [
              ["system", "As the system"],
              ["dark", "Dark"],
              ["light", "Light"],
            ]),
            toggle("play_before", "Play it before the cut too"),
            toggle("play_after_drag", "Play again after I drag"),
            toggle("tape", "Tape measure"),
            toggle("offers", "Offer to answer clear cases unheard"),
          ),
        ),
      ),
      tuner.node,
    ),
    el(
      "div",
      { id: "foot" },
      el("div", { id: "offer", class: "panel", hidden: true }),
      el(
        "div",
        { id: "bar", class: "panel" },
        key("again", "Replay", "Space", () => play()),
        key("prev", "Back", "Left", () => go(-1)),
        key("undo", "Undo", "Z", undo),
        key("mark", "Marker", "M", () => mark(), { "aria-pressed": "false" }),
        el("span", { class: "gap" }),
        key("rej", "Reject", "R", () => answer("rejected"), { class: "b no" }),
        key("acc", "Accept", "Enter", () => answer("accepted"), { class: "b go" }),
      ),
    ),
  );
}

function pull() {
  const wave = $("wave");
  const place = (e) => {
    const box = wave.getBoundingClientRect();
    return [e.clientX - box.left, e.clientY - box.top, box.width];
  };
  wave.addEventListener("pointermove", (e) => {
    const [px, py, w] = place(e);
    const v = picture();
    if (!drag) {
      wave.style.cursor = grab(wave, v, px, py) ? "ew-resize" : "default";
      return;
    }
    const t = v.from + (px / w) * (v.to - v.from);
    const cut = { ...drag.cut };
    if (drag.part === "cut_out")
      cut.cut_out = Math.max(v.from + cut.fade / 2, Math.min(t, cut.cut_in - 0.02));
    if (drag.part === "cut_in")
      cut.cut_in = Math.min(v.to - cut.fade / 2, Math.max(t, cut.cut_out + 0.02));
    const longest = 2 * Math.min(cut.cut_out - v.from, v.to - cut.cut_in);
    if (drag.part === "fade_out") cut.fade = 2 * (cut.cut_out - t);
    if (drag.part === "fade_in") cut.fade = 2 * (t - cut.cut_in);
    cut.fade = Math.max(0.01, Math.min(cut.fade, longest));
    drag.cut = cut;
    drag.moved = true;
    numbers();
    draw();
  });
  wave.addEventListener("pointerdown", (e) => {
    const [px, py] = place(e);
    const part = grab(wave, picture(), px, py);
    if (!part) return;
    e.preventDefault();
    wave.setPointerCapture(e.pointerId);
    stopSound();
    lights();
    drag = { part, cut: { ...cur().cut }, moved: false };
  });
  const drop = () => {
    if (!drag) return;
    const { cut, moved } = drag;
    if (moved) move(cut);
    else drag = null;
  };
  wave.addEventListener("pointerup", drop);
  wave.addEventListener("pointercancel", () => {
    drag = null;
    numbers();
    draw();
  });
  $("over").addEventListener("click", (e) => {
    const box = $("over").getBoundingClientRect();
    const t = ((e.clientX - box.left) / box.width) * project().length;
    const far = (c) => Math.abs(c.cut.cut_out - t);
    const nearest = [...cuts()].sort((a, b) => far(a) - far(b))[0];
    if (!nearest) return;
    at = nearest.id;
    render(true);
  });
}

const KEYS = {
  enter: () => answer("accepted"),
  r: () => answer("rejected"),
  m: () => mark(),
  " ": () => play(),
  z: undo,
  arrowleft: () => go(-1),
  arrowright: () => go(1),
  t: () => like("tape", !likes().tape),
  1: () => play("before"),
  2: () => play("after"),
};
addEventListener("keydown", (e) => {
  if (!root || document.querySelector("dialog[open]")) return;
  const typing = e.target.matches("input:not([type=checkbox],[type=range]),select");
  const key = e.key.toLowerCase();
  // The arrows move a slider, and everything else goes on as usual: it can be moved and played.
  if (e.target.matches("input[type=range]") && key.startsWith("arrow")) return;
  if ((e.ctrlKey || e.metaKey) && key === "z" && !typing) {
    e.preventDefault();
    undo();
    return;
  }
  if (e.ctrlKey || e.metaKey || e.altKey || typing || e.target.matches("summary")) return;
  if (!started) return;
  // A button that was tabbed to does its own thing.
  if (e.target.matches("button") && (key === "enter" || key === " ") && !e.target.closest("#bar"))
    return;
  if (!KEYS[key]) return;
  e.preventDefault();
  if (!e.repeat) KEYS[key]();
});

export function redraw() {
  if (!root) return;
  drawWhole();
  draw();
}

const size = new ResizeObserver(() => {
  if (!root) return;
  heads();
  redraw();
});

export async function start(app) {
  pieces.clear();
  peaks = [];
  declined = "";
  if (!cuts().some((c) => c.id === at)) at = queue()[0]?.id ?? null;
  tuner = panel(state, {
    tune,
    rest,
    find,
    episode: () => {
      stopSound();
      root = null;
      episode();
    },
  });
  taken = null;
  tuned ??= cuts().every((c) => c.decision === "open");
  root = build();
  showSettings(tuned);
  app.replaceChildren(root);
  scrollTo(0, 0);
  pull();
  size.observe(app);
  render(false);
  peaks = (await attempt(() => ask("overview", { steps: 1600 }))) || [];
  drawWhole();
}

export function stop() {
  stopSound();
  size.disconnect();
  root = null;
}
