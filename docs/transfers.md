# Transfers

How recordings get from the devices that made them to the host that keeps them. This is the
agreed model for every change that touches delivery; [design.md](design.md) describes the parts
in detail, and [CONTEXT.md](../CONTEXT.md) holds the vocabulary.

- **Version:** 2 (2026-12-23)
- **Checked by:** `scripts/check_transfer_invariants.py` (a pre-commit hook, so `task hygiene` and
  CI run it): every invariant below names the tests that hold it, and each named test must
  exist. Renaming or deleting one of those tests fails the hook until this file says what
  checks the invariant now.

## How to change this document

1. Invariants are numbered `T1`, `T2`, ... and a number is never reused or renumbered. A rule
   that no longer holds is marked **Retired in vN** with the reason, not deleted.
2. Changing what an invariant promises (not just its wording or its tests) bumps the version and
   adds a line to [Changes](#changes) naming the decision and who made it. A product rule comes
   from David; record his words and the date.
3. A gap is a bead. An invariant the code does not meet yet lists its bead under **Gaps**; the
   PR that closes the bead adds the test to **Checked by** and drops the gap.
4. A new test that holds an invariant says so in a comment (`// transfers: T7`), so whoever
   changes it later sees the promise it keeps.

## The model

Castcorder delivers recordings the way Syncthing syncs folders.

- **Owed items.** Each device has a set of items it owes each host: every finished track (its
  media file, sidecar and timing metadata; a FLAC copy and its original), every closed log file,
  that the host does not yet hold verified. The device's outbox is the list; the host's manifest
  (`Offered`, `Verified`) is the receipt. A device can owe several hosts at once.
- **Reachable peers.** A host is reachable when its app runs and a connection to it can be made
  (LAN, direct through the rendezvous, or a relay). Being in a call, which room or call is open,
  which page or window shows, whether anyone looks at it: none of these matter.
- **Sync whenever possible.** Whenever a device owes a reachable host, the items move, in
  priority order, unless one of a short, closed list of holds applies (T5). Nothing else may
  stop or delay a transfer. Work on what has arrived (FLAC conversion, alignment, WAV policy,
  transcripts) never gates arrival, and arrival never waits for that work.
- **Who drives it.** On an install, delivery is a service of the app's background process: it
  runs whenever the app runs (tray included), knows every host the install owes, and dials each
  itself. A page drives delivery only where nothing else can, which is a browser guest (David,
  2026-12-17: no hidden windows; an install's backend connects to every host it owes). The host side is already a service: the host process pulls from whatever
  connects.

### The service, per kind of device

| Device                                        | Where its outbox lives                                       | Who delivers it                                                                         |
| --------------------------------------------- | ------------------------------------------------------------ | --------------------------------------------------------------------------------------- |
| Host machine, native microphone               | written straight into the library                            | nothing to deliver                                                                      |
| Host machine, a page's microphone             | the page's OPFS                                              | the host's pages (the home included) over loopback, unpaced (target: as for an install) |
| App guest (an install joining another's call) | the call window's OPFS, handed over to the app's data folder | the app's service, every host (in a call, the call connection for that call's tracks)   |
| Browser guest                                 | the browser profile's OPFS                                   | the page, while one of that host's pages is open (the only option a browser leaves)     |

## Invariants

Paths in **Checked by** are relative to `castcorder/crates/`; `file.rs::name` is a test function
in that file, and a bare path is a test file or browser-test section as a whole.

### T1. Running is the only precondition

A transfer between a device and a host proceeds whenever both apps run and can connect. Leaving
a call or a room, closing or hiding a window, going back to the home, being in another room's
call, or no call being open at all never stops or delays it (holds in T5 aside). An install
delivers from its background process; only a browser guest depends on an open page.

- Source: David, 2026-12-16 ("only whether both apps' background processes run matters") and
  2026-12-17 (Syncthing model; transfers are a service, not a frontend issue).
- Checked by: `castcorder-app/tests/sync_only.rs::a_guest_that_left_syncs_over_a_sync_only_connection_beside_another_rooms_call`,
  `castcorder-core/tests/cross_call_sim.rs::a_sync_only_connection_files_by_key_and_survives_the_call_opening`,
  `castcorder-client/browser-test/lib/ownsync.mjs`, `castcorder-client/browser-test/lib/rooms.mjs`,
  `castcorder-app/tests/sync_only.rs::the_install_key_delivers_its_call_window_s_take_with_the_window_s_delegation`,
  `castcorder-link/src/identity.rs::a_delegation_names_its_principal_for_exactly_the_delegate_key`,
  `castcorder-app/src/install_key.rs::only_a_delegation_for_this_install_s_key_is_kept`,
  `castcorder-app/tests/sync_only.rs::the_install_delivers_what_its_call_window_owes_two_hosts_with_no_window`,
  `castcorder-app/src/remembered.rs::every_hosts_latest_link_is_kept`,
  `castcorder-core/tests/outbox_sim.rs::a_handed_over_item_is_no_longer_pending`,
  `castcorder-client/browser-test/lib/handoff.mjs`,
  `castcorder-app/tests/sync_only.rs::the_install_dials_a_host_at_once_when_it_comes_online`
  (cast-5udb.4: a host that is one of the install's contacts is dialled the moment presence
  shows it online, whatever the backoff)
- Gaps: a host that is not one of the install's contacts has no presence to show it online, so
  it is reached on the service's backoff alone (at most 5 minutes after it starts).

### T2. Nothing is deleted before the host holds it durably

A device deletes an item only after the host has verified every byte against the offered root
and synced `Verified` to its manifest; the DONE that permits the delete is sent after that.
App guests keep their copy 7 more days; browser guests delete on confirmation.

- Source: design.md "Never losing data" 3 and 6.
- Checked by: `castcorder-core/tests/outbox_sim.rs::every_track_arrives_bit_exact_through_cuts_crashes_and_restarts`,
  `castcorder-core/tests/identical_tracks_sim.rs::identical_track_added_mid_sync_is_not_confirmed_by_the_earlier_done`,
  `castcorder-core/src/disk_outbox.rs::a_delivered_copy_is_kept_seven_days_then_swept`
- As built (cast-5udb.5): the install's disk outbox turns a confirmed item's record into
  `<id>.kept` with the time of confirmation and keeps its data; the delivery service sweeps
  copies older than 7 days each round. The call window's OPFS copy is dropped once handed over,
  as before: the kept copy is the one on disk.

### T3. Nothing unverified carries a recording's name

A track still arriving is `<file>.partial` on the host and is renamed only once verified, so no
file under a recording's final name is incomplete. Older in-place files migrate on load.

- Source: 2026-12-16 missing audio (#282).
- Checked by: `castcorder-core/tests/partial_name_sim.rs::a_track_received_in_place_by_an_older_version_moves_to_partial_and_resumes`,
  `castcorder-core/tests/partial_name_sim.rs::a_crash_after_verified_but_before_the_rename_is_finished_on_load`,
  `castcorder-core/src/disk_outbox.rs::a_verified_copy_is_held_and_nothing_unverified_has_its_name`,
  `castcorder-core/src/disk_outbox.rs::a_copy_that_does_not_match_its_offer_is_refused_and_starts_over`,
  `castcorder-core/src/disk_outbox.rs::an_item_of_a_page_s_outbox_is_copied_verified_and_kept_there_too`,
  `castcorder-app/src/handoff.rs::the_call_window_hands_an_item_over_in_pieces`

### T4. Every cut resumes

A transfer cut by anything (a lost link, a crash or restart of either end, a reload, a quit)
resumes from the units already verified, on the next connection of the same device to that
host, however much later. What is left of a partly delivered track (sidecar, timing) is offered
again on its own.

- Source: design.md "Never losing data" 4.
- Checked by: `castcorder-transfer/tests/transfer.rs::cuts_with_graceful_disconnect_and_with_crash`,
  `castcorder-transfer/tests/transfer.rs::header_corruption_resets_connection_then_resumes`,
  `castcorder-core/tests/outbox_sim.rs::every_track_arrives_bit_exact_through_cuts_crashes_and_restarts`,
  `castcorder-client/src/leftover.rs::a_sidecar_and_timing_left_after_the_wav_was_delivered_are_offered`,
  `castcorder-core/src/disk_outbox.rs::a_cut_copy_resumes_and_a_held_item_survives_a_crash`

### T5. Holds are a closed list

Only these stop or delay a transfer. A new one needs a version bump (see above).

1. **A take records.** While a take records on the host, the host asks for nothing new from any
   device (data already asked for still lands). Target: equally, a device asks for nothing new
   to be sent while it records a take anywhere, so a delivery to host A never competes with a
   take on host B.
2. **Video waits for a direct path.** Video is pulled only over a connection known to be direct:
   a relay's bytes are billed to the project (cast-btf). Audio and logs go over any path.
3. **The host refuses an item.** A device kicked from the room, a call the device was never in,
   an absurd size, a device over its offer bound: the item stays on the device.
4. **FLAC copy grace.** A guest's audio track (not from a phone's browser) waits up to 15 s for its FLAC
   copy before its WAV is offered, and the device's video waits with it (audio goes first); the copy supersedes the WAV whenever it is ready (T11).
5. **No room on the host's disk.** An item that does not fit (16 MiB is left for everything else)
   waits on its device, and what fits goes on. The host says so wherever the item is listed (T13)
   and asks for it by itself once there is room: nobody reconnects or offers it again.

- Source: David ("with current exceptions, like not transferring while recording",
  2026-12-17); cast-btf; the security review (offer limits).
- Checked by: `castcorder-core/tests/video_sync_sim.rs::a_video_pull_waits_while_a_take_records`,
  `castcorder-core/tests/relay_video_hold_sim.rs::video_waits_for_a_direct_connection_while_audio_and_logs_sync`,
  `castcorder-core/tests/relay_video_hold_sim.rs::a_video_transfer_under_way_pauses_when_the_connection_turns_relayed`,
  `castcorder-host/src/call.rs::video_needs_a_known_direct_path`,
  `castcorder-app/tests/sync_only.rs::a_kick_also_closes_the_kicked_devices_sync_only_connection_and_its_pull`,
  `castcorder-core/tests/offer_limits.rs::a_track_that_cannot_fit_the_disk_is_noted_and_nothing_is_allocated_for_it`,
  `castcorder-core/tests/full_disk_sim.rs::a_track_without_room_waits_while_a_smaller_one_goes_on_and_comes_once_there_is_room`,
  `castcorder-core/tests/offer_limits.rs::one_device_cannot_offer_without_bound`,
  `castcorder-client/browser-test/lib/flaccopy.mjs`,
  `castcorder-app/tests/sync_only.rs::the_install_holds_while_a_take_records_and_paces_in_a_call`
  (hold 1 on an install: while its call window records a take, for any host, the delivery
  service sends nothing to any host; cast-5udb.3)

### T6. Uploads never starve a live call

A device in a live call paces its uploads to the link (a token bucket that backs off when the
round trip rises, and speeds up only while uploads use what it allows, so a quiet stretch does not
make the next upload start too fast); out of a call it sends at full speed, and the host machine's own pages over
loopback are never paced. Target: pacing is device-wide, so every upload of a device in any
live call is paced, whichever host it goes to.

- Source: David, 2026-12-09 (#257).
- Checked by: `castcorder-client/src/pacer.rs::unpaced_uploads_fill_the_queue_and_paced_ones_do_not`,
  `castcorder-client/browser-test/journey.mjs`,
  `castcorder-client/src/pacer.rs::a_share_of_the_rate_refills_that_share`,
  `castcorder-client/src/pacer.rs::a_quiet_call_does_not_raise_the_rate`,
  `castcorder-client/src/pacer.rs::a_promised_allowance_is_not_given_out_again`,
  `castcorder-app/src/delivery.rs::in_a_call_the_service_sends_at_the_page_s_pace`,
  `castcorder-app/tests/sync_only.rs::the_install_holds_while_a_take_records_and_paces_in_a_call`
  (on an install the call window's page measures the link and reports it (upload_pace); it
  and the delivery service each send at half of it, whichever host each sends to; cast-5udb.3)

### T7. One order per device, and the better item goes first

A device's items go one at a time in this order: audio, then video, then logs; within audio,
FLAC copies and every other audio item before any original WAV; the newest call first; then the
oldest take; then the main microphone, all its parts, before backup microphones; then by name. A transfer under way yields to any newly offered item that ranks
before it, keeps what it received, and resumes when it is back on top.

- Source: design.md "Rooms and calls" (newest call first, #280); David 2026-11-29 (FLAC first).
- One recording offered over two connections of a device (on an install, its call window's page and
  the delivery service) goes over one of them and is confirmed on both; if that one ends, the other
  carries on from there. What is handed over to the service while it delivers joins that order.
- Checked by: `castcorder-core/tests/two_connections_sim.rs::a_recording_offered_over_two_connections_is_sent_over_one_and_confirmed_on_both`,
  `castcorder-core/tests/two_connections_sim.rs::the_other_connection_takes_over_where_the_first_stopped`,
  `castcorder-app/tests/sync_only.rs::the_install_holds_while_a_take_records_and_paces_in_a_call`,
  `castcorder-core/src/sync.rs::audio_before_video_then_oldest_take_first`,
  `castcorder-core/src/sync.rs::logs_sort_after_audio_and_video_of_any_take`,
  `castcorder-core/src/sync.rs::every_part_of_the_main_microphone_goes_before_a_backup_of_its_take`,
  `castcorder-core/src/sync.rs::originals_whose_flac_went_first_follow_all_other_audio`,
  `castcorder-core/tests/cross_call_sim.rs::an_older_calls_transfer_yields_to_the_current_calls_track_and_resumes`,
  `castcorder-core/tests/original_yields_sim.rs::the_copy_supersedes_an_original_in_flight_and_the_original_resumes`,
  `castcorder-core/tests/video_sync_sim.rs::audio_of_every_take_syncs_before_video_and_video_lands_beside_its_timing`

### T8. Devices never wait for each other

The host pulls from every connected device at once, one item at a time from each: each device's
uplink is its own and usually the scarce side. A device in the call that is still syncing does
not hold back a sync-only one, or the reverse. There is no priority between devices.

- Source: David, 2026-12-09 (#258: Rachel's take waited behind Greg's 1.9 GB).
- Checked by: `castcorder-app/tests/sync_only.rs::a_guest_that_left_syncs_over_a_sync_only_connection_beside_another_rooms_call`

### T9. Processing never gates arrival, and never waits for the slowest

Each track is converted to FLAC on its own thread as it lands. Alignment runs on what has
arrived and runs again as more arrives; no take waits for its slowest guest. A track still
arriving is left alone.

- Source: David, 2026-12-09 (#265).
- Checked by: `castcorder-host/src/local.rs::a_track_is_converted_as_it_lands_and_one_still_arriving_is_left_alone`,
  `castcorder-align/src/lib.rs::a_take_with_one_track_in_is_usable_while_another_still_arrives`

### T10. WAV copies are host storage policy only

Whether the host keeps a WAV beside its verified FLAC is a host default ("Keep WAV copies") with
a per-room override. It never changes what guests record or send. A WAV goes only once its item
is verified, no transfer is open on it, and its FLAC reads back matching.

- Source: David, 2026-12-09 and 2026-12-16 (cast-yztg).
- Checked by: `castcorder-host/src/local.rs::keep_wav_false_deletes_only_after_a_verified_flac`,
  `castcorder-host/src/local.rs::a_take_folder_drops_only_verified_wavs_whose_flac_matches`,
  `castcorder-host/src/room/tests.rs::a_room_keeps_its_wav_policy_or_follows_the_host`,
  `castcorder-host/src/call/sim.rs::a_room_says_whether_wavs_stay_else_the_host_default`,
  `castcorder-client/browser-test/lib/keepwav.mjs`

### T11. FLAC first, the original after

A guest offers each audio track's 24-bit FLAC copy under the track's name and the float WAV
as `<track>-original` after all other audio. If the WAV is already on its way when the copy is
ready, the copy preempts it and the WAV resumes later from where it stopped. The host aligns from
the copy and again from the original once it lands; to a producer the take is ready to edit once
the copies are in. A phone's browser sends only the WAV: a second file costs it battery and data.

- Source: David, 2026-11-29 and 2026-12-09 (#259) for app guests; every other guest but phones
  since the walkthrough of 2026-12-23 (a copy of speech is about a quarter of the WAV).
- Checked by: `castcorder-core/tests/original_yields_sim.rs::the_copy_supersedes_an_original_in_flight_and_the_original_resumes`,
  `castcorder-align/tests/synthetic.rs::a_guests_flac_copy_aligns_first_and_its_original_takes_over_once_here`,
  `castcorder-client/browser-test/lib/flaccopy.mjs`

### T12. Acceptance depends on the call, never on what is live

The host files an item into the call it names if the device is in that call's device list (or
its manifests) and was not kicked from the room. It reads only that call's folder, never which
room or call is live or which call the device is in now, so any later connection can deliver.

- Source: design.md "Rooms and calls", "Background sync".
- Checked by: `castcorder-core/tests/cross_call_sim.rs::a_sync_only_connection_files_by_key_and_survives_the_call_opening`,
  `castcorder-core/tests/cross_call_sim.rs::a_new_call_leaves_what_is_under_way_going_into_the_last_one`,
  `castcorder-client/src/scope.rs::a_take_of_one_room_syncs_from_another_rooms_page`,
  `castcorder-host/src/room/tests.rs::sync_only_admits_by_device_key_and_refuses_a_banned_device`,
  `castcorder-host/src/call/sim.rs::a_take_is_filed_in_its_own_room_while_somebody_still_delivers`

### T13. What is owed is always visible

A device shows its own owed items and where each stands; the host's home lists every item still
to arrive per call with the reason (receiving, next in line, device offline); producers in a
call see others' owed items. A track still recording is not owed yet, unless its device is gone:
a device that recorded a take, is not connected and has offered no audio of it is listed as
missing until it offers it or the host stops waiting. The take's `aligned` folder says so too.

- Source: David, 2026-12-16 (#286, #289); the never-offered track, walkthrough 2026-12-23.
- Checked by: `castcorder-host/src/call/routing.rs::the_home_lists_every_track_still_expected_with_where_it_stands`,
  `castcorder-host/src/call/routing.rs::the_home_lists_who_dropped_out_before_offering_their_track`,
  `castcorder-host/src/stillarriving.rs::the_note_names_who_is_missing_until_nobody_is_waited_for`,
  `castcorder-client/browser-test/lib/missing.mjs`,
  `castcorder-client/src/delivery.rs::a_track_goes_recording_waiting_uploading_delivered`,
  `castcorder-client/src/syncbanner.rs::my_files_owed_count_waiting_and_uploading_only`,
  `castcorder-client/src/syncbanner.rs::a_producer_sees_everyone_elses_files_still_owed_across_takes`,
  `castcorder-client/browser-test/lib/syncbanner.mjs`,
  `castcorder-client/src/leftcall.rs::a_guest_is_told_to_go_only_once_nothing_is_owed`,
  `castcorder-client/browser-test/lib/goodbye.mjs`

### T14. Stopping what delivers asks first, and updates wait

Anything that would stop the only thing delivering asks first: a browser page with items left
warns before it closes; the app warns before Quit while it owes a reachable host. An automatic
update installs only once the app has been quiet, including no transfers either way.

- Source: David, 2026-12-16; #273.
- Checked by: `castcorder-app/src/autoupdate.rs::only_a_quiet_app_in_the_tray_updates_by_itself`,
  `castcorder-app/src/quitting.rs::quitting_with_uploads_pending_asks_first`,
  `castcorder-app/src/quitting.rs::a_quiet_app_quits_without_asking`,
  `castcorder-client/browser-test/lib/goodbye.mjs`
- Gaps: the update's quiet check does not see the host machine's own page outbox. (The
  service's delivery under way holds an update, and Quit names what the disk outbox owes:
  cast-5vyz.)

## Current behaviour against the target

| Area                              | Today                                                                                               | Target                                                                               | Bead                            |
| --------------------------------- | --------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ------------------------------- |
| Who delivers an app guest's files | the app's background process, for every owed host, no windows (in a call: the call connection)      | the same                                                                             | done (#299, cast-5udb.6)        |
| Where an app guest records        | the call window's OPFS, under a WebCrypto device key the backend cannot use                         | the app's data folder; the install's own key, accepted for the device the host knows | done (#296, #298)               |
| Who starts a delivery             | the device; an install also the moment presence shows a contact host online                         | also the host: it asks an online device that owes it (presence, contact link)        | done for contacts (cast-5udb.4) |
| Recording hold                    | host-wide (any take on this host stops new requests from every device and room)                     | also device-wide (a device recording anywhere sends nothing new)                     | done for installs (cast-5udb.3) |
| Pacing                            | per page: the page in a live call paces its own uploads                                             | per device: every upload of a device in any live call is paced                       | done for installs (cast-5udb.3) |
| Retention after confirmation      | app guests keep 7 days (the install's disk outbox); browser guests delete                           | app guests keep 7 days, browser guests delete                                        | done (cast-5udb.5)              |
| Quit with items owed              | warns (#296)                                                                                        | warns                                                                                | done                            |
| Browser guest                     | the page delivers while open; `beforeunload` warns; the lobby says to come back in the same browser | the same: a browser leaves no other option                                           | none                            |
| Host side                         | the host process pulls from every connection at once; conversion and alignment on their own threads | the same                                                                             | none                            |

## Target design for the install's delivery service

The parts already exist as libraries; the change is where they run.

1. **Record to disk.** An app guest's tracks are written by the app process into its data
   folder (`outbox/<host>/...`), as the host machine's native microphone already is
   (castcorder-capture-gst, castcorder-recorder). The call window keeps the live call, meters and
   UI. Until native capture covers every source an app guest can pick, the call window hands
   each finished track to the process over the bridge (a local copy, verified by hash, then
   removed from OPFS): either way the outbox ends up on disk, owned by the process.
2. **One device identity.** The install signs sync-only offers with its own key (as contact
   links and presence already do). An install that recorded under its call window's WebCrypto
   key has that key sign, once, a statement that the install key speaks for it; the host keeps
   it as an alias of the device it knows (the same mechanism as an upgraded device's old
   record), so membership, trust and each call's device list still match.
3. **Outbox and uploader in Rust.** `castcorder_core::GuestOutbox` over the disk port, one
   sync-only connection per owed host dialled with `castcorder-transport` `dial` through the
   rendezvous mailbox or the LAN (as contact links do), with the usual backoff while the host is
   unreachable and at once when presence shows it online. One scheduler for the device, so holds
   and pacing (T5.1, T6) are decided once for every host.
4. **The host asks.** The host knows what each device owes (`library::unfinished`). When an
   install that owes it shows online, it asks over a contact link (or the install's own presence
   ping) and the service connects. Browser guests cannot be reached this way and keep the page
   path.
5. **Tests.** The service is sans-IO over the clock, net and disk ports, so the whole-host sim
   (ADR 0003) runs it against a real host: a device that owes two hosts delivers to both with no
   window; quit and restart mid-transfer resume; a take on host B holds and paces the delivery
   to host A.

### Slices

Epic cast-5udb. Each is one bead and one PR, in this order; the first two do not depend on each other.

1. **cast-5udb.1 (done, #296).** An app-owned outbox on disk: the call window copies each finished item (FLAC
   copy, WAV, sidecar, timing) to the app process over the bridge, written as `.partial` and
   renamed only once it matches the offer's size and root (T3). OPFS is left alone and the page
   keeps delivering as today; when the page's delivery confirms an item, the app drops its disk
   copy. Nothing delivers from disk yet, so nothing regresses and nothing is stranded.
2. **cast-5udb.2 (done, #298).** The install's key speaks for the call window's device: a statement signed once by
   the WebCrypto key, and the host's alias for it (admission, membership, each call's device
   list).
3. **cast-5vyz (done, #299) and cast-5udb.6 (done).** The delivery service: the Rust outbox and
   uploader dialling every owed host sync-only, retrying with backoff; every host's latest call
   link is kept; the update's quiet check counts it. This closes "only the last call link". The
   call window, once the app answers `outbox_ready`, drops each item it handed over (outside a
   call) and never opens a sync-only connection itself; the service leaves the window's host to
   a page that does not hand over (an older client). Nothing is sent by the service while the
   window is in a call (until cast-5udb.3, now paced instead). Dialling at once on presence came with cast-5udb.4.
4. **cast-5udb.3 (done).** Device-wide holds and pacing in the service (T5.1, T6): while the call
   window records a take the service sends nothing; in a call it sends at half the pace the
   page measures for the link (`upload_pace`), the page's own uploads at the other half.
5. **cast-5udb.4 (done).** The host asks an online install that owes it (T1). As built: presence
   is the ask. A host that is one of the install's contacts pings it when the host starts and
   answers its pings; the moment presence shows the host online, the service dials it, whatever
   its backoff. A host that is not a contact waits for the backoff (at most 5 minutes).
6. **cast-5udb.5 (done).** App guests keep delivered items 7 days (T2).

Later and optional: native capture for every source an app guest can pick, which takes the
webview out of the recording path and makes slice 1's hand-off unnecessary.

## Changes

- **v2 (2026-12-23).** T5: a track the host's disk has no room for is a hold (5) instead of a
  refusal (part of 3), so it arrives by itself once there is room, as T1 promises. Found in the
  AI walkthroughs David asked for: the refusal was silent and the take read "saved". Decided in
  that work, not by David.
- **v1 (2026-12-17).** First version: the Syncthing model (David, 2026-12-17), T1-T14 from the
  decisions of 2026-11-29 to 2026-12-17, and the install's delivery service as a target (David,
  2026-12-17: "transfers should be a service issue, not a frontend issue").
