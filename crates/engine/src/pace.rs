//! The limits for the speed, and the times at which they count.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use jiff::{ZonedDateTime, civil::DateTime};
use mountli_storage::Speed;

use crate::{Hours, Settings};

/// How late a limit may begin and end.
const LOOK_AGAIN: Duration = Duration::from_secs(20);

pub struct Pace {
    speed: Speed,
    settings: Mutex<Settings>,
}

impl Pace {
    pub fn new(speed: Speed, settings: Settings) -> Arc<Self> {
        let pace = Arc::new(Self { speed, settings: Mutex::default() });
        pace.set(settings);
        pace
    }

    pub fn set(&self, settings: Settings) {
        *self.settings.lock().unwrap_or_else(PoisonError::into_inner) = settings;
        self.look(ZonedDateTime::now().datetime());
    }

    fn look(&self, now: DateTime) {
        let settings = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        let counts = settings.hours.as_ref().is_none_or(|hours| hours.contain(now));
        let limit = |limit| if counts { limit } else { 0 };
        self.speed.set(limit(settings.upload), limit(settings.download));
    }

    /// Ends together with the runtime. The clock of the system decides, also after the time has changed.
    pub async fn follow(self: Arc<Self>) {
        loop {
            tokio::time::sleep(LOOK_AGAIN).await;
            self.look(ZonedDateTime::now().datetime());
        }
    }
}

impl Hours {
    /// From 22.00 to 6.00 is one night, and it belongs to the day on which it began.
    fn contain(&self, now: DateTime) -> bool {
        let minute = now.hour() as u16 * 60 + now.minute() as u16;
        let workday = |day: DateTime| !self.workdays || day.weekday().to_monday_zero_offset() < 5;
        let yesterday = || now.yesterday().is_ok_and(workday);
        if self.from < self.to {
            (self.from..self.to).contains(&minute) && workday(now)
        } else {
            (minute >= self.from && workday(now)) || (minute < self.to && yesterday())
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn a_limit_counts_at_its_times() {
        // The 1st of January 2027 is a Friday.
        let at = |day, hour, minute| date(2027, 1, day).at(hour, minute, 0, 0);
        let day = Hours { from: 8 * 60, to: 17 * 60 + 30, workdays: true };
        for (now, counts) in [
            (at(1, 7, 59), false),
            (at(1, 8, 0), true),
            (at(1, 17, 29), true),
            (at(1, 17, 30), false),
            (at(2, 12, 0), false),
        ] {
            assert_eq!(day.contain(now), counts, "{now}");
        }
        let night = Hours { from: 22 * 60, to: 6 * 60, workdays: true };
        for (now, counts) in [
            (at(1, 21, 59), false),
            (at(1, 22, 0), true),
            (at(2, 5, 59), true),
            (at(2, 6, 0), false),
            (at(2, 23, 0), false),
            (at(4, 1, 0), false),
            (at(5, 1, 0), true),
        ] {
            assert_eq!(night.contain(now), counts, "{now}");
        }
        assert!(Hours { workdays: false, ..night }.contain(at(2, 23, 0)));
        // The same twice is the whole day.
        assert!(Hours { from: 60, to: 60, workdays: false }.contain(at(2, 0, 30)));
    }
}
