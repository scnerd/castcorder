//! How a call's start reads in a list: the day in words with the time, so
//! that two calls of one day can be told apart without their folder names.

/// A local date and time, as `js_sys::Date` gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
    /// All four digits.
    pub year: u32,
    /// From 0.
    pub month: u32,
    /// The day of the month.
    pub date: u32,
    /// From 0, Sunday.
    pub weekday: u32,
    /// From 0 to 23.
    pub hours: u32,
    /// From 0 to 59.
    pub minutes: u32,
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

impl Local {
    /// "Mon, Nov 17", with the year when it is not `this_year`.
    pub fn day(&self, this_year: u32) -> String {
        let day = format!(
            "{}, {} {}",
            DAYS[self.weekday as usize % 7],
            MONTHS[self.month as usize % 12],
            self.date
        );
        if self.year == this_year {
            day
        } else {
            format!("{day} {}", self.year)
        }
    }

    /// "09:05".
    pub fn clock(&self) -> String {
        format!("{:02}:{:02}", self.hours, self.minutes)
    }

    /// "Mon, Nov 17, 09:05".
    pub fn when(&self, this_year: u32) -> String {
        format!("{}, {}", self.day(this_year), self.clock())
    }
}

/// The line that says which call joining lands in.
pub fn next_call(live: bool, call: Option<&str>) -> String {
    match call {
        Some(c) if live => format!("Live in the call of {c}"),
        Some(c) => format!("Joining continues the call of {c}"),
        None => "Joining starts a new call".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: Local = Local {
        year: 2026,
        month: 10,
        date: 17,
        weekday: 2,
        hours: 9,
        minutes: 5,
    };

    #[test]
    fn two_calls_of_one_day_read_apart() {
        let later = Local { hours: 20, ..AT };
        assert_eq!(AT.when(2026), "Tue, Nov 17, 09:05");
        assert_eq!(later.when(2026), "Tue, Nov 17, 20:05");
        assert_eq!(AT.when(2027), "Tue, Nov 17 2026, 09:05");
    }
}
