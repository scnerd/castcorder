//! The order of the rooms on the home: the one a weekly show needs next is
//! at the top, not wherever its name sorts.

use std::cmp::Reverse;

/// Where a room goes in the list, before its name: the live one, then rooms
/// made and not used yet, then the latest call first, and last the room every
/// install starts with, until it is used. `latest` is when its latest call
/// started.
pub fn rank(live: bool, default: bool, latest: Option<u64>) -> (u8, Reverse<u64>) {
    let group = match latest {
        _ if live => 0,
        None if !default => 1,
        Some(_) => 2,
        None => 3,
    };
    (group, Reverse(latest.unwrap_or(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_show_recorded_last_is_on_top_whatever_its_name() {
        let mut rooms = [
            ("Bonus", rank(false, false, Some(50))),
            ("my-show", rank(false, true, None)),
            ("Old show", rank(false, false, Some(10))),
            ("weekly", rank(false, false, Some(90))),
            ("brand new", rank(false, false, None)),
            ("live one", rank(true, false, Some(20))),
        ];
        rooms.sort_by_key(|(name, r)| (*r, name.to_lowercase()));
        assert_eq!(
            rooms.map(|(n, _)| n),
            [
                "live one",
                "brand new",
                "weekly",
                "Bonus",
                "Old show",
                "my-show"
            ]
        );
    }
}
