//! The whole host through the rendezvous: a guest opens the call link, its
//! offer goes sealed through the mailbox to the host's registration, the
//! production handler opens it and the call loop answers, and the answer
//! becomes a real connection, under the default faults.

use std::time::Duration;

use castcorder_port_net::LinkConfig;
use str0m::media::MediaKind;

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
fn two_guests_join_through_the_rendezvous(seed: u64) -> Vec<Duration> {
    let mut w = World::new(seed);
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
        two_guests_join_through_the_rendezvous(seed);
    }
}

/// As [`super::call::the_same_seed_gives_the_same_run`], through the
/// rendezvous.
#[test]
fn the_same_seed_gives_the_same_run_through_the_rendezvous() {
    for seed in 7..=14 {
        assert_eq!(
            two_guests_join_through_the_rendezvous(seed),
            two_guests_join_through_the_rendezvous(seed),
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

/// Two guests who reach the host only through its relay join, then A talks to
/// B for five minutes while the rendezvous's relay credentials, which last a
/// minute, are renewed five times (each a new allocation beside the live one,
/// then an ICE restart onto it), every link as `link`: the world, and how many
/// of A's frames were sent and how many B heard.
fn relayed_call(seed: u64, link: LinkConfig) -> (World, usize, usize) {
    let mut w = World::new(seed);
    w.net.set_default_link(link);
    w.behind_nat = true;
    w.turn_ttl = Duration::from_secs(60);
    registered(&mut w);
    w.run_until(Duration::from_secs(10), "a relayed address", |w| {
        w.host.relayed().is_some()
    });
    let first = w.host.relayed();
    let (a, _rpc_a, _) = w.join(1);
    let (b, _rpc_b, _) = w.join(2);
    assert_eq!(w.live().guests, 2);
    // 50 frames a second, as a microphone sends them.
    w.step = Duration::from_millis(20);
    let end = w.now() + Duration::from_secs(300);
    let mut sent = 0;
    while w.now() < end {
        a.borrow_mut().send_audio(format!("a-{sent}").as_bytes());
        sent += 1;
        w.run_for(w.step);
    }
    w.run_for(Duration::from_millis(500));
    assert_ne!(
        w.host.relayed(),
        first,
        "the relay moved to a renewed allocation"
    );
    let heard = b.borrow().received_from("", MediaKind::Audio).len();
    (w, sent, heard)
}

#[test]
fn relayed_guests_stay_in_the_call_across_relay_renewals() {
    // Slow, jittery links that lose nothing: each renewal's ICE restart costs
    // a moment, and the call goes on over the newest allocation.
    let (mut w, sent, heard) = relayed_call(
        21,
        LinkConfig {
            loss_per_million: 0,
            ..super::faulty()
        },
    );
    let stats = w.host.relay_stats();
    assert!(
        stats.allocations >= 6,
        "one allocation per renewal: {stats:?}"
    );
    assert_eq!(stats.failures, 0, "{stats:?}");
    assert_eq!(
        w.turn.expired_refusals, 0,
        "no request used expired credentials"
    );
    assert_eq!(w.live().guests, 2, "nobody was dropped");
    assert!(
        heard * 100 >= sent * 99,
        "B heard {heard} of {sent} frames across the renewals"
    );
}

#[test]
fn relayed_guests_stay_in_the_call_across_relay_renewals_on_lossy_links() {
    // The default faults (2% loss), ten seeds; 8 of them dropped a guest at
    // some renewal (4 s of silence, or ICE disconnected) before cast-n3jb:
    // - guests are offered a renewed allocation only once it has a permission
    //   for each of them, else a guest that moved at once sent into a relay
    //   that dropped it until a lost permission request was retried;
    // - while a restart is unanswered the host sends the guest's datagrams
    //   from the old and the new allocation, since the guest may no longer
    //   hear the old one and the answer needs the host's SCTP acks;
    // - any DTLS/RTP/RTCP datagram is liveness, not only a control frame,
    //   which one lost chunk of the (5-chunk) answer holds back.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
    for seed in 1..=10 {
        let (mut w, sent, heard) = relayed_call(seed, super::faulty());
        assert_eq!(w.live().guests, 2, "seed {seed}: nobody was dropped");
        assert!(
            heard * 100 >= sent * 85,
            "seed {seed}: B heard {heard} of {sent} frames across the renewals"
        );
    }
}
