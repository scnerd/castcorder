// How what several people say is laid out as text: a paragraph for each turn. Where people talk at
// the same time, their words are on lines under each other, lined up in time as in sheet music, so
// that whole sentences can still be read and it is seen what goes together (L8).
import { el, state } from "/app.js";

const PAUSE = 1.2; // a turn ends at a pause this long if someone else speaks in it,
const LONG = 4; // and at one this long in any case
const FULL = 90; // a turn with more words than this is split at its next short pause
const FEW = 4; // words that are no paragraph of their own when someone goes on after a turn
const CLOSE = 0.6; // talk on another line that is this close together is one stretch
const WIDE = 42; // characters on the widest line of a piece that is never broken

// Splits what each person says into turns: {track, words}, in the order they start. A word is
// [track, text, start, end], and `words` are in the order they start.
function turns(words) {
  const all = [];
  const last = new Map(); // each one's turn that may go on
  let latest = null; // the word that was said last, by anyone
  words.forEach((word, i) => {
    const [track, , a] = word;
    const turn = last.get(track);
    const pause = turn ? a - turn.end : Infinity;
    const between = latest !== null && words[latest][0] !== track && words[latest][2] > (turn?.end ?? 0) - 0.2;
    const over = pause > LONG || (pause > PAUSE && between) || (pause > 0.5 && turn.words.length > FULL);
    if (over) {
      const fresh = { track, words: [i], start: a, end: word[3] };
      all.push(fresh);
      last.set(track, fresh);
    } else {
      turn.words.push(i);
      turn.end = Math.max(turn.end, word[3]);
    }
    latest = i;
  });
  return all;
}

// The paragraphs: {track, start, goesOn, over}, where `words` is the turn itself and `over` is what
// others say during it. Someone who goes on after the turn has the rest in a paragraph of their own.
export function paragraphs(words) {
  const waiting = turns(words);
  const done = [];
  let main = null;
  while (waiting.length) {
    const turn = waiting.shift();
    if (main && turn.start < main.end) {
      const during = turn.words.filter((i) => words[i][2] < main.end - 0.1);
      const rest = turn.words.slice(during.length);
      // Someone who starts a moment early has not talked over anyone.
      const early = rest.length && (during.length < 2 || rest.length > 4 * during.length + 4) && during.length < 3;
      if (!early && during.length) {
        main.over.push(...during);
        // The last few words of a sentence stay with it.
        if (rest.length <= FEW) {
          main.over.push(...rest);
          main.end = Math.max(main.end, turn.end);
        } else {
          const next = { track: turn.track, words: rest, start: words[rest[0]][2], end: turn.end, goesOn: true };
          const place = waiting.findIndex((t) => t.start > next.start);
          waiting.splice(place < 0 ? waiting.length : place, 0, next);
        }
        continue;
      }
    }
    main = { ...turn, over: [] };
    done.push(main);
  }
  return done;
}

// What is in a paragraph, in order: a word by itself, or a piece where several people talk, as
// {lines: [{track, words: [{i, from, to}]}], columns}.
export function pieces(words, { track, words: own, over }) {
  const out = [];
  const others = [...over].sort((a, b) => words[a][2] - words[b][2]);
  let next = 0; // of the turn itself
  while (others.length) {
    // One stretch of talk by others, and what is said meanwhile.
    const some = [others.shift()];
    let end = words[some[0]][3];
    while (others.length && words[others[0]][2] < end + CLOSE) {
      end = Math.max(end, words[others[0]][3]);
      some.push(others.shift());
    }
    const start = words[some[0]][2];
    while (next < own.length && words[own[next]][3] <= start + 0.05) out.push(own[next++]);
    const meanwhile = [];
    while (next < own.length && words[own[next]][2] < end - 0.05) meanwhile.push(own[next++]);
    out.push(...broken(words, track, [...some, ...meanwhile].sort((a, b) => words[a][2] - words[b][2])));
  }
  return [...out, ...own.slice(next)];
}

// Breaks a stretch into pieces that are not too wide, so that the text can wrap between them.
function broken(words, first, some) {
  const out = [];
  let now = [];
  const wide = new Map();
  for (const i of some) {
    const [track, text] = words[i];
    const long = (wide.get(track) || 0) + text.length + 1;
    if (long > WIDE) {
      out.push(now);
      now = [];
      wide.clear();
    }
    wide.set(track, long > WIDE ? text.length + 1 : long);
    now.push(i);
  }
  out.push(now);
  // Where nobody else speaks, the words need no lines.
  return out.flatMap((piece) => (piece.every((i) => words[i][0] === first) ? piece : [lined(words, first, piece)]));
}

function lined(words, first, piece) {
  const starts = [];
  for (const i of piece) if (!starts.length || words[i][2] > starts.at(-1) + 0.08) starts.push(words[i][2]);
  const column = (i) => starts.findLastIndex((t) => t <= words[i][2]) + 1;
  const speak = new Set(piece.map((i) => words[i][0]));
  const tracks = [first, ...[...speak].filter((t) => t !== first)].filter((t) => speak.has(t));
  const lines = tracks.map((track) => {
    const own = piece.filter((i) => words[i][0] === track);
    const at = own.map(column);
    // Two short words of one person never share a column.
    for (let k = 1; k < at.length; k++) at[k] = Math.max(at[k], at[k - 1] + 1);
    return { track, at, own };
  });
  const columns = Math.max(starts.length, ...lines.flatMap((l) => l.at)) + 1;
  return {
    columns,
    lines: lines.map(({ track, at, own }) => ({
      track,
      words: own.map((i, k) => ({ i, from: at[k], to: at[k + 1] ?? columns })),
    })),
  };
}

const by = (track) => state.project.tracks[track].name;
export const name = (track) => el("b", { class: "who", style: `--who: var(--t${track % 6})` }, by(track));

// What a paragraph shows, where `show(i)` is what shows a word. Several people talking at once are
// on lines under each other.
export function set(words, turn, show) {
  return pieces(words, turn).flatMap((piece) => {
    if (typeof piece === "number") return [show(piece), " "];
    const box = el("span", { class: "lanes" });
    piece.lines.forEach(({ track, words }, row) => {
      box.append(el("span", { class: "lane-of", style: `grid-area: ${row + 1} / 1; --who: var(--t${track % 6})` }, by(track)));
      for (const { i, from, to } of words) {
        const node = el("span", { style: `grid-area: ${row + 1} / ${from + 1} / auto / ${to + 1}` }, show(i));
        box.append(node);
      }
    });
    return [box, " "];
  });
}
