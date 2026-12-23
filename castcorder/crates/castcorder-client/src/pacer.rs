//! Pacing of the outbox's uploads while a call is live.
//!
//! Tracks go to the host over the call's own connection, so an upload sent as
//! fast as the data channel takes it fills the guest's uplink queue: the
//! round trip grows, the browser's bandwidth estimate falls, and live audio
//! and video degrade until co-hosts drop (David, 2026-12-09, once uploads
//! started). The pacer lets the outbox send at a rate that follows the link:
//! it grows slowly while uploads use it and the round trip stays near its
//! floor, and halves the moment a queue builds. It is a token bucket plus
//! that controller, with no browser types, so it is tested here against a
//! model link.

/// Slowest the uploads go while the call is live: 24 KB/s, about 200 kbit/s.
pub const MIN_RATE: f64 = 24.0 * 1024.0;
/// Fastest while the call is live: 1 MB/s.
pub const MAX_RATE: f64 = 1024.0 * 1024.0;
/// Where a call's uploads start: 64 KB/s.
pub const START_RATE: f64 = 64.0 * 1024.0;
/// Growth per second of calm (gentle: the queue it overshoots by is felt in the call).
const GROW: f64 = 12.0 * 1024.0;
/// The part of a second's allowance the uploads must have used for a calm
/// round trip to count as room for more.
const USED: f64 = 0.5;
/// How much the round trip may exceed its floor before the uploads back off.
const QUEUE_S: f64 = 0.04;
/// The smallest burst the bucket allows, so one frame always fits.
const MIN_BURST: f64 = 20.0 * 1024.0;

/// The token bucket and its rate controller.
#[derive(Clone, Debug)]
pub struct Pacer {
    rate: f64,
    tokens: f64,
    last: f64,
    base_rtt: f64,
    seen: u64,
    share: f64,
    /// Bytes sent since the last [`Pacer::observe`].
    used: f64,
    /// Whether another sender uses the rest of the rate.
    elsewhere: bool,
}

impl Pacer {
    /// A pacer at the starting rate, its clock at `now_s` seconds.
    pub fn new(now_s: f64) -> Self {
        Pacer {
            rate: START_RATE,
            tokens: MIN_BURST,
            last: now_s,
            base_rtt: f64::INFINITY,
            seen: 0,
            share: 1.0,
            used: 0.0,
            elsewhere: false,
        }
    }

    /// Bytes per second the uploads may use now.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Use only `share` (0 to 1) of the rate: in the app, the install's
    /// delivery service sends beside this page on the same uplink and gets
    /// the rest (cast-5udb.3).
    pub fn set_share(&mut self, share: f64) {
        self.share = share.clamp(0.0, 1.0);
    }

    /// Whether the install's delivery service is sending on this uplink too:
    /// then a calm link says something about the rate although this page
    /// sends little or nothing.
    pub fn set_elsewhere(&mut self, sending: bool) {
        self.elsewhere = sending;
    }

    /// How many times [`Pacer::observe`] has been called.
    pub fn observations(&self) -> u64 {
        self.seen
    }

    fn refill(&mut self, now_s: f64) {
        let dt = (now_s - self.last).max(0.0);
        self.last = now_s;
        let rate = self.rate * self.share;
        let burst = (rate * 0.1).max(MIN_BURST);
        self.tokens = (self.tokens + rate * dt).min(burst);
    }

    /// How many bytes may be sent now.
    pub fn room(&mut self, now_s: f64) -> f64 {
        self.refill(now_s);
        self.tokens.max(0.0)
    }

    /// `n` bytes are promised to a send on its way: nobody else gets them.
    pub fn grant(&mut self, n: f64) {
        self.tokens -= n;
    }

    /// A promise of `n` bytes ([`Pacer::grant`]) is over; what it sent is
    /// counted by [`Pacer::spent`].
    pub fn settle(&mut self, n: f64) {
        self.tokens += n;
    }

    /// `n` bytes were sent.
    pub fn spent(&mut self, n: f64) {
        self.tokens -= n;
        self.used += n;
    }

    /// Once a second, from the connection's stats: the round trip (seconds,
    /// `None` if the browser does not say) and the browser's estimate of the
    /// outgoing bitrate (bits per second, 0 if unknown).
    pub fn observe(&mut self, rtt_s: Option<f64>, available_bps: f64) {
        self.seen += 1;
        // A calm link proves a rate only while the uploads use it. Growing
        // between takes would start the next upload far above what the link
        // carries, and every take's first seconds would fill the queue.
        let tried = self.elsewhere || self.used >= USED * self.rate * self.share;
        self.used = 0.0;
        if let Some(rtt_s) = rtt_s {
            // Firefox counts whole milliseconds: 0 is a fast link, not an
            // unknown one (uploads on a LAN never sped up).
            let rtt_s = rtt_s.max(0.001);
            // The floor follows the lowest seen, rising slowly so a route
            // change does not pin the pacer at its minimum for good.
            self.base_rtt = if self.base_rtt.is_finite() {
                (self.base_rtt * 1.01).min(rtt_s).max(0.0)
            } else {
                rtt_s
            };
            if rtt_s > self.base_rtt + QUEUE_S {
                self.rate = (self.rate * 0.5).max(MIN_RATE);
            } else if tried {
                self.rate = (self.rate + GROW).min(MAX_RATE);
            }
        }
        // The browser's own estimate (`available_bps`) is not a cap: while the
        // call's media is the only traffic it stays near the media's rate, so
        // capping uploads by it would hold them at the minimum on a healthy
        // link. It is passed in only to be logged.
        let _ = available_bps;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shared link: `cap` bytes/s carries live media (`media` bytes/s,
    /// always sent first) and the uploads behind it in one queue, as a
    /// guest's uplink does. Its round trip is `base` plus the queue's drain
    /// time. Returns (the worst queue delay seen after warm-up, bytes of
    /// upload delivered).
    fn run(pace: bool, cap: f64, media: f64, secs: u32) -> (f64, f64) {
        let base = 0.04;
        let mut p = Pacer::new(0.0);
        let mut queue = 0.0_f64; // bytes waiting
        let mut worst = 0.0_f64;
        let mut delivered = 0.0;
        let step = 0.05;
        let mut t = 0.0;
        while t < secs as f64 {
            // Media goes out every step.
            queue += media * step;
            // The uploader sends what it is allowed (unpaced: as much as the
            // 1 MB data-channel window leaves room for, so the queue stays
            // about 1 MB deep).
            let up = if pace {
                let r = p.room(t);
                p.spent(r);
                r
            } else {
                (1024.0 * 1024.0 - queue).max(0.0)
            };
            queue += up;
            // The link drains.
            let out = (cap * step).min(queue);
            queue -= out;
            delivered += (out - media * step).max(0.0).min(up);
            let delay = queue / cap;
            if t > 5.0 {
                worst = worst.max(delay);
            }
            if ((t * 20.0).round() as u64).is_multiple_of(20) {
                p.observe(Some(base + delay), 0.0);
            }
            t += step;
        }
        (worst, delivered)
    }

    #[test]
    fn unpaced_uploads_fill_the_queue_and_paced_ones_do_not() {
        // A 2 Mbit/s uplink carrying 1.2 Mbit/s of live audio and video.
        let (cap, media) = (250_000.0, 150_000.0);
        let (bad, _) = run(false, cap, media, 60);
        let (good, delivered) = run(true, cap, media, 60);
        assert!(bad > 1.0, "unpaced queue delay {bad}");
        assert!(
            good < 0.4 && good < bad / 3.0,
            "paced queue delay {good} (unpaced {bad})"
        );
        assert!(
            delivered > 20.0 * 1024.0 * 20.0,
            "paced uploads still progress: {delivered}"
        );
    }

    #[test]
    fn backs_off_on_a_queue_and_grows_when_calm() {
        let mut p = Pacer::new(0.0);
        p.observe(Some(0.04), 0.0);
        let r0 = p.rate();
        p.spent(r0);
        p.observe(Some(0.04), 0.0);
        assert!(p.rate() > r0);
        let r1 = p.rate();
        p.observe(Some(0.40), 0.0);
        assert!(p.rate() < r1 * 0.7);
        for _ in 0..100 {
            p.observe(Some(1.0), 0.0);
        }
        assert_eq!(p.rate(), MIN_RATE);
        for _ in 0..200 {
            p.spent(p.rate());
            p.observe(Some(0.04), 0.0);
        }
        assert_eq!(p.rate(), MAX_RATE);
    }

    /// Firefox reports a LAN's round trip as 0 ms. That is calm, and a browser
    /// that reports none says nothing either way.
    // transfers: T6
    #[test]
    fn a_round_trip_of_zero_is_a_calm_link() {
        let mut p = Pacer::new(0.0);
        p.spent(p.rate());
        p.observe(None, 0.0);
        assert_eq!(p.rate(), START_RATE, "unknown");
        for _ in 0..10 {
            p.spent(p.rate());
            p.observe(Some(0.0), 0.0);
        }
        let r = p.rate();
        assert!(r > 2.0 * START_RATE, "{r}");
        p.spent(r);
        p.observe(Some(0.03), 0.0);
        assert!(p.rate() > r, "a slower path is not a queue");
        p.observe(Some(0.4), 0.0);
        assert!(p.rate() < r, "a queue still is");
    }

    /// A quiet stretch says nothing about what the link carries: the upload
    /// after it starts no faster than the last one went.
    // transfers: T6
    #[test]
    fn a_quiet_call_does_not_raise_the_rate() {
        let mut p = Pacer::new(0.0);
        for _ in 0..600 {
            p.observe(Some(0.04), 0.0);
        }
        assert_eq!(p.rate(), START_RATE, "ten quiet minutes");
        p.set_share(0.5);
        p.set_elsewhere(true);
        p.observe(Some(0.04), 0.0);
        assert!(p.rate() > START_RATE, "the install's service is sending");
        let r = p.rate();
        p.set_elsewhere(false);
        p.observe(Some(0.04), 0.0);
        assert_eq!(p.rate(), r);
        p.spent(r * 0.4);
        p.observe(Some(0.04), 0.0);
        assert!(p.rate() > r, "most of this page's half was used");
    }

    /// Requests on their way to the worker share one allowance: two asked for
    /// at once used to get it twice, and the burst filled the uplink.
    // transfers: T6
    #[test]
    fn a_promised_allowance_is_not_given_out_again() {
        let mut p = Pacer::new(0.0);
        let first = p.room(0.0);
        p.grant(first);
        assert_eq!(p.room(0.0), 0.0, "already promised");
        p.settle(first);
        p.spent(first / 2.0);
        assert_eq!(p.room(0.0), first / 2.0, "what was not sent comes back");
    }

    #[test]
    fn the_bucket_limits_a_burst_and_refills_over_time() {
        let mut p = Pacer::new(0.0);
        let r = p.room(0.0);
        assert!(r >= 20.0 * 1024.0);
        p.spent(r);
        assert!(p.room(0.0) < 1.0);
        let later = p.room(1.0);
        assert!(later > 19.0 * 1024.0 && later <= MIN_BURST.max(START_RATE * 0.1) + 1.0);
    }

    /// cast-5udb.3: with half the rate given to the install's delivery
    /// service, the page's uploads refill at half the rate, so the two
    /// together stay within what the link was found to carry.
    // transfers: T6
    #[test]
    fn a_share_of_the_rate_refills_that_share() {
        let mut full = Pacer::new(0.0);
        let mut half = Pacer::new(0.0);
        half.set_share(0.5);
        let mut sent = [0.0, 0.0];
        let mut t = 0.0;
        while t < 20.0 {
            for (i, p) in [&mut full, &mut half].into_iter().enumerate() {
                let r = p.room(t);
                p.spent(r);
                sent[i] += r;
            }
            t += 0.05;
        }
        let ratio = sent[1] / sent[0];
        assert!((0.45..0.6).contains(&ratio), "half the bytes: {ratio}");
    }
}
