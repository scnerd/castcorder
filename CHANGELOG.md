# Changelog

Notable changes to Castcorder, newest first, in the
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format. Versions follow
[Semantic Versioning](https://semver.org/). Add an entry under `[Unreleased]` with
any change a host or guest would notice; `task release:prepare VERSION=X.Y.Z`
moves them under the new version (docs/release.md).

## [Unreleased]

### Fixed

- "Start at login" is on only when it starts this copy of Castcorder. On Windows an older copy could
  start instead and keep the installed one from hosting, so its rooms showed "Host offline" to
  everyone while Settings said Start at login was on. Turning it on now replaces that entry, or says
  what to turn off when Windows needs an administrator for it.

## [0.1.6] - 2026-12-28

### Added

- Rooms you joined on other people's computers now look like your own rooms on the home page: a Join
  button, Copy link, and whether the room is live and who is in it. If you are a producer there, the
  ... menu also starts a fresh call or invites your contacts, and past calls can be continued. The
  room's host needs this version too for all of it to show.

- Settings has an App section with "Start at login" and "Report a bug", which were in the tray menu.
  The tray's Start at login and the one in Settings always show the same state.

- During a call, the host's Recordings panel also lists what earlier calls still owe, in any room, so
  the host can ask someone who is right there.

- After a call, the host's "You left" page has "Open recordings folder".

- A guest who joined by link sees one large message after leaving: "Please wait, sending your
  recording", then a green "All done. You can close this page." The screen stays awake until then.

- The name you type to join your own first call is kept as your name; the home page no longer asks
  for it again.

- Opening the call link in a second tab says that this browser is in the call already, before it
  adds you a second time.

- Marks: while a take records, a producer presses M or the new Mark button to mark the moment, then
  picks Retake, Good bit or Cut (keys 1 to 3), types a name, or leaves it. The marks are in the
  take's Audacity label file and Audition marker file, and in the Recordings panel, where they can
  be renamed or removed later. Those files no longer list where each recording begins and ends.

- Someone without headphones is told when their microphone picks up the others from the
  speakers, and during a take so are the producers ("Hears the others" on the tile). The call
  cancels that echo, so nobody heard it, but the recording kept it. The page asks for headphones
  before joining. A host who joins with the machine's own microphone is covered too.

- Someone who talks while muted is told that the others can't hear them, with a button to unmute.

- Someone who opens the call link while a take is being recorded, late or after a reload, is told
  so before they join.

- The host's rooms page says who is in a live call.

- Each take in Recordings has "Open to edit" on the host machine: it opens the take's lined-up
  tracks, one file per microphone. A note in each call's folder ("WHICH FILES TO EDIT.txt") says
  what its files are.

- Before joining, a call link names the room it opens, also to someone new (not for a room with
  a password), and says when the host isn't online yet or the link no longer works.

- "End call for everyone", for producers in the call and on the host's rooms page: the take
  stops, everyone leaves, and recordings still being sent go on.

- Settings, Updates shows the installed version (a beta reads as "0.1.6 beta, built
  2026-12-14").

- Settings, Updates has a "Check for updates" button, as the tray menu does, and says what
  it found; once an update is downloaded it offers Restart to update.

- A producer who leaves while a take records is asked first: stop it and leave, or leave it
  recording. The question says whether anyone left in the call could stop it.

- The host's rooms page says when a take is recording and has a Stop take button, so a take
  can be stopped after every producer has left the call.

- Producers are told when someone drops out of the call during a take, and the count at the top
  says so too ("2 of 2 recording, 1 gone").

- A microphone so loud that it distorts is told to whoever speaks into it, and during a take to
  the producers ("Too loud" on the tile, "1 too loud" at the top): editing cannot repair that.

- Someone made a producer during the call is told so, and what they can do now.

- The desktop app says when the last recording of a call has arrived ("HTZ Podcast: every recording
  is here"), once everyone has left it.

- Past calls are listed with their day and time, so two calls of one day can be told apart. Deleting
  one asks clearly, and Escape keeps it.

- A room renamed while you were away shows its new name in "Rooms you joined" and in the lobby.

- The password field is ready to type in when a call asks for a password; "Updates" is in the
  Settings menu.

- A room's settings, its call link and the host's identity are saved whole or not at all: a crash
  while saving can no longer lose a room's people and password.

- "Start new call" works while recordings are still being sent: they go on into the call they
  were recorded in. Moving to another call shows that call's own chat and transcript.

- Whatever the host refuses a producer is said in the call; before, the button just did nothing.

- A last row of tiles that is not full sits in the middle, and on a phone your own picture no
  longer covers the last person's level.

- A microphone that gives no sound at all is said, before and during a take: to the person whose
  it is, and to producers ("No sound" on that tile, "2 of 2 recording, 1 silent").

- The Devices dialog shows the level of each recorded microphone, backups included. Removing a
  backup mid-take no longer closes the dialog, and says what it recorded is kept.

- Changing a microphone mid-take no longer raises "not with the host yet" for the rest of the take.

- Your recordings lists camera tracks before they are sent, not only audio, and numbers the parts
  of a track split mid-take.

- Room settings in a call are switches with what each does, instead of buttons.

- When a take ended while someone was disconnected, for one because the host restarted, they
  are told so when they are back, instead of talking on as if it still recorded.

- Someone who drops out of the call during a take and does not come back is listed as
  missing, in the call, after leaving it and on the rooms page. Before, their recording was
  never mentioned and the take looked complete.

- The rooms page says whom to ask for recordings that are still to arrive, with a message to
  copy for them, and each call says whether all its recordings are here. "Stop waiting" takes
  one that will never come off the list; it is still saved if it does come.

- A take's `aligned` folder holds a "STILL ARRIVING.txt" note naming whose recordings are not
  there yet, until they are.

- Reloading or closing a guest's browser page during a take asks first.

### Changed

- Installers and updates are about 270 MB smaller: they no longer carry the speech model that makes
  the live transcript. Castcorder downloads it once, in the background, after installing or after
  this update, and keeps it from then on (on Windows it keeps the one already installed). Calls and
  recordings never wait for it; a call that is on when it arrives is transcribed from then on.
  Settings, Transcript shows how far it is. For computers that cannot download it, each release has
  an installer with `-full` in its name that has the model inside.

- Help text is shorter everywhere: Settings, rooms, contacts, the lobby and the call. Details that
  only some people need are behind a "?" beside the control, shown on hover, focus or tap.

- The home page lists the room in use first, then the one recorded last, not in the order of their
  names. Join stays at the top of a room's card while recordings are still to arrive.

- Guests see "Recording" on every tile during a take, not only on the host's and their own. What is
  wrong with someone's recording is still told only to producers and to them.

- Notices about recordings still being sent count recordings, not files: a microphone is one, also
  while both its FLAC copy and its original are on their way.

- Video tiles stay where they are when a notice appears above them, instead of rearranging.

- The call page is a fifth of its size (5 MB instead of 27), so a guest's first visit loads faster.

- A take can be edited much sooner when guests join from a browser: like the app, their browser
  sends a compact 24-bit copy of each track first (about a quarter of the size for speech), then the
  original. Recordings says "ready to edit" once every copy is in. Phones send only the original.

- Someone who switches microphone or reconnects during a take is one lined-up file to edit. Each
  part used to be a file of its own.

- After a take, everything from your main microphone is sent before your backup microphones.

- When a late recording arrives, the aligned tracks already in the folder keep their timing
  and are left as they are, so editing can start before everyone's is in. Before, a late track
  that had started earliest moved the start of the take and rewrote all of them.

- A guest who joins before the host has started Castcorder reads that the host isn't online yet
  and that they will join by themselves, instead of a count of attempts. The host's rooms page
  says when guests can't join by link because it is not online.

- Contacts: what became of a link you made or pasted is said in the Add contact panel, not
  behind it; Enter adds a pasted link, and a wrong one stays there to be corrected. After
  inviting someone to a room there is a Join button beside it.

- On macOS and Linux a computer goes by its own name to contacts, instead of "This computer".

- A guest no longer reads "Take saved" for a moment before their recording is even sent.

- Aligned tracks end a second after the take was stopped, so they are all of one length
  whichever arrived first.

- Recordings from someone who is not connected say "device offline" instead of "waiting to
  send".

- Takes of an earlier call are aligned as each recording arrives, as in the open call, instead
  of only once all of them have.

- On a page narrower than 1600 px, People no longer opens by itself beside the transcript, so
  the call keeps most of the page. The top bar's buttons stay on one row on a laptop.

- The Recordings panel names your tracks in words ("Take 3, microphone: delivered") instead of
  by file, and says each thing once.

- Recordings that wait for a take to stop say so, on the rooms page and after leaving a call,
  instead of "next in line".

- Aligned tracks are named `<track>.aligned.flac` (or `.aligned.wav`), like `.lossy.flac`, so
  one copied out of the take's `aligned` folder is still told apart from its raw track.
  Re-aligning an older take replaces its old-named aligned files.

### Fixed

- A producer let in as a trusted person, or made a producer on another of their devices, can continue
  a past call; the host used to refuse them.

- After leaving, a guest's page could say that all recordings reached the host while the last one
  was still being prepared. It now waits for it.

- Closing a guest's page always asks first while a recording is not with the host yet: also in the
  call once a take stopped, and right after leaving.

- Transcription on a Windows PC with no graphics card is many times faster: the installers built
  the speech engine without optimization.

- On Linux, joining a call in the app's own window said "Reconnecting..." for ever: the system's web
  component there cannot run calls. The window now opens the call in your browser instead.

- Joining with the host machine's own microphone uses the name you typed, on the tile and in the file
  names. It was always "host".

- "Resume" under "Transcript paused" says why nothing happens on a host that has no speech model.

- In the app, a blocked microphone or camera no longer points you to an address bar the app lacks.

- On a busy computer, the note that somebody's microphone picks up the others (no headphones) could
  take minutes or never come: every short hang of the page started the listening over. It could also
  stay away for a whole call on any computer, by an unlucky timing of the microphone's readings.

- A take could be saved in another room's folder: when a call in one room followed a call in another
  on the same day while somebody's recording from the first was still arriving.

- A long recording on a slow computer starts on its way to the host 15 seconds after the take, as
  meant. It waited until its smaller copy was completely made, which can take minutes.

- A backup microphone is lined up with the rest of the take. In Chrome and in the app it was placed
  too early by as long as the call page had been open before the backup was added, which moved every
  other track of the take as well and kept the backup recording for 5 seconds after the stop.

- In the app, a guest's recordings could be sent twice at once while they were still in the call: by
  the call window and by the app itself. It took twice the upload, and the host could then drop the
  guest's connection. Each recording now goes once.

- In the app, a take's small compressed copy no longer waits until the big original is sent.

- The app no longer reads every recording it still owes from the disk each time it looks for a host
  that is away, and no longer offers a recording again every five seconds that its host refused.

- A take says who was in the call but not recorded ("Greg not recorded"), for example because their
  browser could not record. Until now such a take just said "saved".

- The home page says "receiving" with its progress while a guest who reopened the link delivers an
  older recording; it said "next in line" for the whole transfer. It also counts a recording once,
  not once for its compressed copy and again for its original.

- A browser guest's recordings are safer until the host has them: the browser is asked not to clear
  them when its disk runs low.

- A recording that arrived after Castcorder had been restarted, before anybody opened the call again,
  was saved but never lined up with the others, and the "STILL ARRIVING" note kept naming that
  person. It is lined up as it arrives, and takes this happened to are put right at the next start.

- Quitting (or a crash) right after a take no longer leaves it without lined-up files: the next
  start finishes them, and the host's own microphone track, without anybody opening the call.

- On a fast connection to the host (the same network, or the same computer), recordings sent from
  Firefox during a call speed up as they do from Chrome. They stayed at the slow starting speed.

- When the host's disk is too full for a recording, the take says "no room on the host's disk"
  instead of "saved". The recording waits on its device and arrives by itself once there is room.

- A device that runs out of storage during a take no longer goes on saying "Recording" while nothing
  is written. The guest and the producers are told, saving goes on by itself once there is room, the
  missing part is silence so the rest stays in time, and what was saved is always sent to the host.

- The host no longer reads "Take saved" while a guest's device is still preparing its recording. The
  take lists them as "waiting to send" from the moment it stops.

- A guest's recording says "delivered" once its original is with the host, not already when its
  compact copy is, so nobody closes the page too early.

- On a slow home connection, sending recordings during a call went out in bursts that ignored their
  own speed limit, and started too fast after a quiet stretch, which delayed everyone's audio by up
  to a third of a second. Uploads now keep to what the connection carries.

- A FLAC of very loud, clipped sound could be tens of megabytes too big (no audio was lost), so it
  took long to arrive. A FLAC block is now never bigger than the samples it holds.

- Joining a room while another room's call is still going no longer says "Waiting for a producer
  to let you in": it says the host is in another call, and the host sees which room and who is
  still in it, and can end that call.

- Enter works where you would expect it: a new room's name, your name and the password in the
  lobby, and setting a room's password.

- Renaming a room, or confirming that a call should be deleted, is no longer interrupted when
  the room's card updates.

- A problem from a failed try at joining no longer stays on screen after the next try works.

- A guest's list of joined rooms, and the lobby, show a room's name rather than its folder's.

- A guest's camera no longer goes missing for everyone else. When the camera opened while the
  page was still connecting, the guest saw their own picture but the others saw a black tile
  until the camera was turned off and on.

## [0.1.5] - 2026-12-14

### Added

- Automatic updates, on by default in Settings, Updates. Castcorder already downloaded new
  versions in the background; now it also installs them by itself, but only once it has been
  quiet for 10 minutes in the tray: never during a call you host or join, while recordings
  are still being sent either way, or while its window is open. It restarts in the tray on
  the new version. Turn it off to update only when you choose.

- Settings has "Keep WAV copies". Every track is also saved as FLAC, which is lossless and about
  half the size; turn this off to delete each WAV once its FLAC copy matches it exactly. A room
  can choose otherwise in its People and settings. Guests send the same either way.

- Chat in calls. The Chat button (under More on a phone) sends a message to everyone in the
  call, and an unread count and a banner show new ones. It works when audio does not, a message
  typed while disconnected is sent once you reconnect, and the chat is saved with the call.

### Changed

- On/off choices (Settings, the lobby's camera, contacts, backup microphones) are toggle
  switches instead of checkboxes. They work from the keyboard and screen readers announce them
  as on or off.

- Video tiles in a call keep their shape and fill the space they have, so three or more people
  are no longer squeezed into a thin column. Hover a tile and press Pin to show that person
  large with everyone else in a strip; Unpin goes back to the grid.

- The live transcript runs for the whole call, not only while a take records. What is said
  between takes shows under "Between takes" and is saved with the call, and the call's top bar
  says "Transcribing" so everyone knows. Muting yourself in the call also stops your transcript.
  A producer can pause and resume it from the Transcript panel; the room remembers the choice.

- Recordings reach the host sooner and take less disk. Each track is converted to FLAC as soon
  as it arrives, and a take is aligned as soon as one track is in, then again as each later one
  lands, instead of waiting for the slowest guest. Browser guests' tracks now align to 24-bit
  FLAC too, not to WAVs of the same size. App guests send their WAV at once and switch to the
  smaller FLAC copy when it is ready.

- Uploads during a call are paced to leave room for the call itself, so call quality no longer
  collapses when guests start sending recordings. The host's home shows each recording still
  arriving, with its progress, on the room's card.

- The live transcript follows new lines as they arrive. Scroll up to read back; "Jump to
  latest" resumes following.

- Your own camera is mirrored in the call, as in the lobby. What others see and what is recorded
  is unchanged.

### Fixed

- Joining a call no longer hangs when the camera is slow or held by another program: the call
  connects without it after 8 seconds and the camera joins when it opens.
- A guest who reconnects after a call now sends their remaining recordings even while other
  guests are still sending theirs.
- Leaving a call in the app on the host's own computer no longer logs an error about saving
  joined rooms.
- The status dot on a track's chip sits centred again.

## [0.1.4] - 2026-12-09

### Added

- Beta updates. Turn on Settings > Updates > Beta updates to get each night's build of the
  newest changes before they reach a release. Off by default; turning it off keeps your version
  until the next release passes it. Not offered for MSI installs.
- Installs on the same network find each other (standard multicast DNS, no name lookups) and send
  contact presence and contact-link setup straight to each other instead of through the
  rendezvous. Being on the LAN grants nothing extra; it only changes the route.
- A guest on the same network as the host connects directly even when the host's firewall
  blocks incoming calls: the host now finds the guest's hidden LAN address (the `.local` name
  browsers give it) over multicast DNS, instead of falling back to the relay.

### Fixed

- The Windows app starts on computers without a Vulkan graphics driver (it failed with
  "vulkan-1.dll was not found"). The installer now ships the Vulkan loader, and transcription
  falls back to the CPU when no GPU is available.
- The tray's Rooms menu no longer lists archived rooms.
- Reaching the rendezvous no longer stalls for about 20 seconds when one of its addresses does
  not answer (a reachability check then failed every other time on some networks): each address
  gets 4 seconds before the next is tried.

## [0.1.3] - 2026-12-06

### Fixed

- A guest's finished track is no longer filed under the previous call when the producer starts a
  new call just as the take stops. The guest's page now decides which call a track belongs to
  when it sends it.

### Changed

- Add a contact always makes a new link with the settings you chose ("Make and copy a new
  link"). Each pending link has its own Copy and Cancel, and the list shows how many are open.
- Copy buttons (room link, call link, contact link) say Copied or Could not copy once the
  clipboard has answered, and buttons show hover, pressed and keyboard-focus states.

## [0.1.2] - 2026-12-05

### Fixed

- A relayed call no longer drops a guest when relay credentials renew. The host's ICE restart
  made it ignore everything the guest's browser still sent on its previous connection for a few
  seconds (media and the call's heartbeats), so the guest was declared gone and had to rejoin.
  On lossy links a guest could still be dropped at the same moment: the host moved guests to the
  renewed relay before the relay would pass their packets, and one lost packet of the restart's
  answer silenced every heartbeat behind it.
- The host no longer shows as offline to guests and contacts for a moment every few minutes. Each
  renewal of the relay credentials reconnected to the rendezvous, and anyone opening the call
  link or calling by contact in that gap was told the host was offline. The new connection now
  takes over before the old one closes.
- A contact no longer shows as offline because your own connection to the rendezvous briefly
  failed. Only an answer from the rendezvous changes whether a contact is shown online.
- Switching microphones mid-take, or stopping a take, no longer loses the last second or so of
  audio a busy browser had captured but not yet saved, and the new microphone's part of the take
  is placed right after the old one's instead of overlapping it.

### Changed

- On Windows, an update uses the same kind of installer the app came from. An app installed with
  setup.exe updates silently and restarts; one installed from the .msi updates with the .msi
  instead of being uninstalled and reinstalled.

## [0.1.1] - 2026-12-04

### Fixed

- Security: the host machine's own page (localhost) now answers only requests from itself, so
  another website open in the same browser can no longer read the call link or control takes.
- Security: a guest's offer of a recording is bounded (size, take number, how many tracks, and
  the free space on the host's disk), so a guest in a room cannot fill the host's disk.
- Security: guests on the same network need the room's call secret like any other guest. The
  LAN links the host shows now carry it (`#lan.<secret>`); an old LAN link without it is refused.
- Security: the app's windows load only the host's own pages or the configured rendezvous.
- On Windows, a host relaying a call over TCP or TLS (TURN) no longer stalls for seconds at a
  time: every read on the relay connection waited 8 s instead of a few milliseconds.
- Transcription retries a passage the speech engine gets stuck repeating ("Thank you. Thank you. ...") instead of showing the loop.

### Changed

- The live transcript shows what someone is saying while they are still talking, as a draft that
  their finished line replaces, and drops a line the transcription engine repeats word for word.
- The host now keeps FLAC copies of guests' tracks as well as its own, and a float recording
  (such as a float microphone or a browser guest) is converted to FLAC too when that loses
  nothing: every sample is checked against the WAV.
- Guests using the app send each recording first as a compact 24-bit FLAC, so the host can use a
  take long before the full-quality original WAV, which follows it, has arrived.

## [0.1.0] - 2026-11-28

First release. Castcorder is a free app for recording podcasts: everyone talks over a live
call while each machine records its own microphone (and camera) locally at full quality, then
hands the files to the host.

### Added

**Hosting and calls**

- A desktop app for Windows, macOS and Linux that hosts rooms silently from the tray. Copy a
  room's call link, send it, and guests join from a browser (Chrome, Edge or Firefox) with no
  account; app users open the link in the app. Several rooms per host, one live call at a time.
- Rooms can wait for a producer, have a password, lock to trusted devices, kick a guest, or
  replace their link if it leaked. Rooms can be renamed and archived; old calls are archived
  from the home.
- Calls work from anywhere: the project's public service introduces guests to hosts, and a
  relay (TURN over UDP, TCP or TLS) carries calls that cannot connect directly. A call that
  goes through a relay says so, and the host sees when its relay allowance is used up.
- A rejoin picks up the same call: take numbers carry on, and "Rooms you joined" lists and
  reopens rooms.
- Producers see and change guests' sources, and can start and stop takes.

**Recording**

- Raw, per-participant tracks written to disk first and delivered to the host after, with a
  safety track of each guest's live stream; WAV, converted to FLAC afterwards, each take in
  its own folder with timing data and tracks aligned to each other.
- Several microphones per person (a backup beside the main mic, including extra inputs on the
  host machine), switchable in the call; a microphone that drops out continues in a new
  segment.
- Optional video recording from browser guests (video from a guest on a relay stays on their
  device until it can be delivered, and the producer is told).
- Nothing is lost: a guest that leaves, closes the tab or loses the host keeps its recordings
  and delivers them whenever the host is next reachable, even days later; a "You left" page
  shows the progress. Change the recordings folder from Settings.
- A live transcript per participant, produced on the host machine with bundled models (no
  downloads, no cloud), with GPU acceleration where available.

**People**

- Link your devices to one person; remove a device from any of them.
- Contacts: add one by sharing a link (choose how long it works and for how many people), see
  when your contacts are online (or appear offline), give them nicknames, share rooms with
  them, invite them to a call from the app or the call window, and trust a contact in a room,
  optionally as a producer.

**The app**

- A home with a pinned left nav: Rooms, Contacts, Settings; short tips that go away once
  learned; a way back home after leaving a call.
- A tray menu to copy a room's link, open the recordings folder, and report a bug.
- Updates: the app checks every 6 hours, downloads in the background and offers "Restart to
  update" (never during a call).
- Help for problems: plain-words join errors, and Report a bug opens a prefilled GitHub issue.

### Fixed

- The lobby's Join button no longer moves a moment after the page loads in Firefox (when the
  "Show device names" offer appeared), so a quick click on Join is no longer lost on the space
  around it.

[0.1.0]: https://github.com/scnerd/castcorder/releases/tag/v0.1.0
[0.1.1]: https://github.com/scnerd/castcorder/compare/v0.1.0...v0.1.1
[0.1.2]: https://github.com/scnerd/castcorder/compare/v0.1.1...v0.1.2
[0.1.3]: https://github.com/scnerd/castcorder/compare/v0.1.2...v0.1.3
[0.1.4]: https://github.com/scnerd/castcorder/compare/v0.1.3...v0.1.4
[0.1.5]: https://github.com/scnerd/castcorder/compare/v0.1.4...v0.1.5
[0.1.6]: https://github.com/scnerd/castcorder/compare/v0.1.5...v0.1.6
[unreleased]: https://github.com/scnerd/castcorder/compare/v0.1.6...HEAD
