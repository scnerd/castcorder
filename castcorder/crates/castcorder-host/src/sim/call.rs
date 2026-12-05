//! The call loop alone: guests on the LAN path (an offer command, as the
//! host's listener passes it on), under the default faults.

use std::time::Duration;

use castcorder_port_clock::Clock;

use super::{World, ip};

/// Two guests join the call over a slow, jittery, lossy network; the call
/// counts both, and when one goes silent (its network partitioned away for
/// good) the host drops it while the other stays. `lossless_sctp_setup`: see
/// [`the_same_seed_gives_the_same_run`]. When each joined and when the
/// silent one was dropped, in simulated time.
fn two_guests_join_and_one_vanishes(seed: u64, lossless_sctp_setup: bool) -> Vec<Duration> {
    let mut w = World::new(seed);
    w.lossless_sctp_setup = lossless_sctp_setup;
    assert_eq!(w.live().guests, 0);
    let (_a, _a_rpc, a_at) = w.join(1);
    let (b, _b_rpc, b_at) = w.join(2);
    assert_eq!(w.live().guests, 2);

    // b's device loses the network for good: the host drops it, a stays.
    let b_ip = b.borrow().local_addr().ip();
    w.net.partition(ip(1), b_ip);
    w.run_until(Duration::from_secs(30), "b dropped", |w| {
        w.live().guests == 1
    });
    let gone_at = w.time.now();
    w.run_for(Duration::from_secs(5));
    assert_eq!(w.live().guests, 1, "a is still in the call");
    vec![a_at, b_at, gone_at]
}

#[test]
fn guests_join_a_call_and_a_silent_one_is_dropped() {
    for seed in [0x5eed_ca11, 1, 2, 3, 4] {
        two_guests_join_and_one_vanishes(seed, false);
    }
}

/// Nothing in the call loop or the transport reads real time or the OS's
/// randomness where it changes timing: the same seed gives the same run,
/// faults included (DTLS retransmit jitter is seeded:
/// [`castcorder_transport::sim::seeded_crypto`]).
///
/// One real-clock read is left, upstream, so nothing is lost while a
/// guest's SCTP association is set up: sctp-proto's `Endpoint::connect`
/// starts the INIT retransmit timer at `Instant::now()`, not the time str0m
/// passes in, so a lost INIT is resent at a moment that depends on real
/// elapsed time.
#[test]
pub(super) fn the_same_seed_gives_the_same_run() {
    for seed in 1..=12 {
        assert_eq!(
            two_guests_join_and_one_vanishes(seed, true),
            two_guests_join_and_one_vanishes(seed, true),
            "seed {seed:#x}"
        );
    }
}

/// A step reads the simulated clock: the host's next deadline is on it.
#[test]
fn a_step_is_driven_by_the_simulated_clock() {
    let mut w = World::new(7);
    let before = w.clock.monotonic();
    let deadline = w.call.step(&mut w.host);
    assert!(
        deadline >= before && deadline < before + Duration::from_secs(3600),
        "the host's deadline is on the simulated clock ({deadline:?}, now {before:?})"
    );
}
