# Text in the apps

Rules for every word a person reads in Castcorder and in the podcast editor: labels, help text,
hover text, messages. Write what the person using the control needs, and nothing about how it was
built. Most controls need only a label.

## Where text goes

Take the first line that fits.

| What it says                                                                             | Where                                 | Limit                                      |
| ---------------------------------------------------------------------------------------- | ------------------------------------- | ------------------------------------------ |
| What the control is                                                                      | The label                             | 2 to 4 words                               |
| Nothing the label does not already say                                                   | Nowhere: delete it                    |                                            |
| Something needed to choose correctly: what is lost, who is affected, what must stay open | Always shown, below the control       | one or two short sentences, 100 characters |
| Useful to some people, once: details, exceptions, what "off" does                        | The "?" beside the control (`Info`)   | 200 characters                             |
| What an icon or a terse button does                                                      | Hover text (`title`) and `aria-label` | 90 characters                              |
| How the app works, for a newcomer                                                        | A tip that goes away (`Hint`)         | one or two sentences                       |
| Addresses, keys, error details                                                           | "Technical details", or the log       |                                            |
| Why it was built this way, how it works inside, what may come later                      | The docs or the code, never the app   |                                            |

Hover text is never the only place for something a person must know: phones have no hover.

## How to write it

- Say the result, not the mechanism: "Off: each WAV is deleted once its FLAC copy is verified."
- Start with the verb or the fact. No "you can", "this lets you", "by itself", "as always".
- One idea per sentence. No reasons, no reassurance, no comparisons with other choices.
- Name what is on the screen, with the label the screen uses.
- A question before something that cannot be undone says what is lost, and what is kept if that is
  in doubt.
- A message after an action is a few words: "Folder opened." It does not explain the setting again.
- An error says what happened, then what to do. It may be longer when each step is needed.
- Use CONTEXT.md's terms for things people see (room, call, take, producer). Say "server", not
  "rendezvous", outside Technical details.

## Example

Before, always shown under "Keep WAV copies":

> Every track is also saved as FLAC: lossless, and about half the size. With this off, a track's
> WAV is deleted once its FLAC copy has been read back and matches it exactly. Each room can choose
> otherwise. Guests send the same either way.

After:

- Always shown: "Off: each WAV is deleted once its FLAC copy is verified."
- Behind "?": "Every track is also saved as FLAC, which is lossless and about half the size. A room
  can have its own setting."
- Deleted: how the copy is checked, and what guests send.

`castcorder-client/tests/ui_text.rs` checks the limits for Castcorder's pages.
