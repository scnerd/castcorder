//! The whole host through the rendezvous: a guest opens the call link, its
//! offer goes sealed through the mailbox to the host's registration, the
//! production handler opens it and the call loop answers, and the answer
//! becomes a real connection, under the default faults.

use std::time::Duration;

use super::{Offered, World};

/// Run until the rendezvous has the host online.
fn registered(w: &mut World) {
    w.run_until(Duration::from_secs(10), "registered", |w| w.online());
}

/// A guest (key byte `key`) offers through the rendezvous: how it went.
fn offer(w: &mut World, key: u8) -> (super::Shared, Offered) {
    let g = w.offer_via_rendezvous(key);
    w.run_until(Duration::from_secs(10), "an answer", |w| {
        w.offered(&g) != Offered::Waiting
    });
    let got = w.offered(&g);
    (g, got)
}

/// The host registers; two guests open the call link and join through the
/// rendezvous; the call counts both. When each joined.
fn two_guests_join_through_the_rendezvous(seed: u64, lossless_sctp_setup: bool) -> Vec<Duration> {
    let mut w = World::new(seed);
    w.lossless_sctp_setup = lossless_sctp_setup;
    registered(&mut w);
    let (a, got) = offer(&mut w, 1);
    assert_eq!(got, Offered::Answered);
    let (_a_rpc, a_at) = w.connect_and_join(&a, 1);
    let (b, got) = offer(&mut w, 2);
    assert_eq!(got, Offered::Answered);
    let (_b_rpc, b_at) = w.connect_and_join(&b, 2);
    assert_eq!(w.live().guests, 2);
    vec![a_at, b_at]
}

#[test]
fn guests_join_a_call_through_the_rendezvous() {
    for seed in [0x00ff_37ed, 5, 6] {
        two_guests_join_through_the_rendezvous(seed, false);
    }
}

/// As [`super::call::the_same_seed_gives_the_same_run`], through the
/// rendezvous.
#[test]
fn the_same_seed_gives_the_same_run_through_the_rendezvous() {
    for seed in 7..=14 {
        assert_eq!(
            two_guests_join_through_the_rendezvous(seed, true),
            two_guests_join_through_the_rendezvous(seed, true),
            "seed {seed:#x}"
        );
    }
}

/// The cast-eb15 story end to end: the rendezvous is redeployed (it forgets
/// the host without closing anything) while a guest is in the call. The
/// guest's call goes on (media never touched the rendezvous), the host
/// notices and registers again, and a guest opening the link after that gets
/// in.
#[test]
fn after_a_redeploy_the_call_goes_on_and_new_guests_still_get_in() {
    let mut w = World::new(11);
    registered(&mut w);
    let (a, _) = offer(&mut w, 1);
    let (_a_rpc, _) = w.connect_and_join(&a, 1);

    w.redeploy();
    assert!(!w.online());
    let before = w.connects().len();
    w.run_until(Duration::from_secs(90), "registered again", |w| {
        w.online() && w.connects().len() > before
    });
    assert_eq!(w.live().guests, 1, "the call went on through the redeploy");

    let (b, got) = offer(&mut w, 2);
    assert_eq!(
        got,
        Offered::Answered,
        "a new guest gets in after the redeploy"
    );
    let (_b_rpc, _) = w.connect_and_join(&b, 2);
    assert_eq!(w.live().guests, 2);
}

/// An offer for a host the rendezvous does not have online is refused by the
/// rendezvous, not lost.
#[test]
fn an_offer_before_the_host_registers_is_refused_host_offline() {
    let mut w = World::new(12);
    assert!(!w.online());
    let (_g, got) = offer(&mut w, 1);
    match got {
        Offered::Refused(why) => assert!(why.starts_with("host_offline"), "{why}"),
        other => panic!("expected host_offline, got {other:?}"),
    }
}

/// cast-ttbj: renewing relay credentials must not take the host offline.
/// Guests open the link every 20 ms from just before the first renewal is
/// due (the Worker's credentials last 10 minutes; the host renews at 80%)
/// until well after: every one is answered, none is told `host_offline`,
/// none waits for good.
#[test]
fn renewing_relay_credentials_never_takes_the_host_offline() {
    let mut w = World::new(13);
    registered(&mut w);
    let first = w.connects().len();
    let renew_at = w.now() + Duration::from_secs(480);
    w.run_for(renew_at - Duration::from_millis(300) - w.now());
    assert_eq!(w.connects().len(), first, "no renewal yet");
    let mut guests = vec![];
    for key in 1..=30u8 {
        guests.push(w.offer_via_rendezvous(key));
        w.run_for(Duration::from_millis(20));
    }
    w.run_for(Duration::from_secs(3));
    assert!(w.connects().len() > first, "the credentials were renewed");
    let missed: Vec<_> = guests
        .iter()
        .enumerate()
        .filter_map(|(i, g)| match w.offered(g) {
            super::Offered::Answered => None,
            other => Some((i + 1, other)),
        })
        .collect();
    assert!(
        missed.is_empty(),
        "not answered around the renewal: {missed:?}"
    );
}
