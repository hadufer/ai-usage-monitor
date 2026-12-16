//! Which limits deserve a Windows notification, and when. Pure logic: the poll
//! loop feeds it every answer and shows what comes back.

use std::time::{Duration, SystemTime};

use crate::models::UsageData;
use crate::pace;
use crate::providers::ProviderId;
use crate::window;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alert {
    /// At this rate the limit lands in this long, before the reset.
    Ahead(Duration),
    /// The limit was used up, and no longer is.
    Back,
}

struct Seen {
    provider: ProviderId,
    lane: usize,
    /// Reset time of the window already warned about, so it is said once.
    warned: Option<SystemTime>,
    exhausted: bool,
}

/// What has been said so far. Kept in memory only: a restart may repeat one
/// warning, which is cheaper than another file to keep in step.
#[derive(Default)]
pub struct Memory(Vec<Seen>);

impl Memory {
    pub fn update(
        &mut self,
        provider: ProviderId,
        usage: &UsageData,
        lanes: &[usize],
        now: SystemTime,
        settings: &pace::Settings,
    ) -> Vec<(usize, Alert)> {
        // A 5-hour window that resets under a spent week gives nothing back.
        let blocked = usage.session.percentage >= 100.0 || usage.weekly.percentage >= 100.0;
        let mut alerts = Vec::new();

        for &lane in lanes {
            let Some(section) =
                window::lane_section(usage, lane).filter(|section| window::reported(section))
            else {
                continue;
            };
            let seen = self.seen(provider, lane);

            let exhausted = section.percentage >= 100.0;
            if std::mem::replace(&mut seen.exhausted, exhausted) && !exhausted && !blocked {
                alerts.push((lane, Alert::Back));
            }

            // Early in a window the projection is mostly noise and there is time
            // to react anyway, so wait until the limit is within a fifth of it:
            // an hour for the 5-hour window, a day and a half for the week.
            let length = window::lane_window(lane);
            let said = matches!((seen.warned, section.resets_at), (Some(warned), Some(reset))
                if !window::moved_on(warned, reset));
            if let Some(to_limit) = pace::time_to_limit(section, length, now, settings)
                .filter(|to_limit| !said && *to_limit <= length / 5)
            {
                seen.warned = section.resets_at;
                alerts.push((lane, Alert::Ahead(to_limit)));
            }
        }
        alerts
    }

    fn seen(&mut self, provider: ProviderId, lane: usize) -> &mut Seen {
        let index = self
            .0
            .iter()
            .position(|seen| seen.provider == provider && seen.lane == lane)
            .unwrap_or_else(|| {
                self.0.push(Seen {
                    provider,
                    lane,
                    warned: None,
                    exhausted: false,
                });
                self.0.len() - 1
            });
        &mut self.0[index]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::UsageSection;
    use crate::window::{LANE_SESSION, LANE_WEEKLY};

    const HOUR: u64 = 3600;

    struct Bench {
        memory: Memory,
        start: SystemTime,
    }

    impl Bench {
        fn new() -> Self {
            Self {
                memory: Memory::default(),
                start: SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 * HOUR),
            }
        }

        /// One poll, `at` seconds in; each window is (percentage, reset in seconds).
        fn poll(&mut self, at: u64, session: (f64, u64), weekly: (f64, u64)) -> Vec<(usize, Alert)> {
            let section = |(percentage, reset): (f64, u64)| UsageSection {
                percentage,
                resets_at: Some(self.start + Duration::from_secs(reset)),
                ..Default::default()
            };
            let usage = UsageData {
                session: section(session),
                weekly: section(weekly),
                ..Default::default()
            };
            self.memory.update(
                ProviderId::ClaudeCode,
                &usage,
                &[LANE_SESSION, LANE_WEEKLY],
                self.start + Duration::from_secs(at),
                &pace::Settings::default(),
            )
        }
    }

    const QUIET_WEEK: (f64, u64) = (10.0, 80 * HOUR);

    #[test]
    fn a_limit_about_to_land_is_said_once_per_window() {
        let mut bench = Bench::new();
        assert_eq!(bench.poll(HOUR, (25.0, 5 * HOUR), QUIET_WEEK), vec![], "three hours away");
        // Three hours in at 80%: the limit lands in 45 minutes, the reset in two hours.
        let alerts = bench.poll(3 * HOUR, (80.0, 5 * HOUR), QUIET_WEEK);
        assert!(matches!(alerts[..], [(LANE_SESSION, Alert::Ahead(left))] if left.as_secs() / 60 == 45));
        assert_eq!(bench.poll(3 * HOUR + 60, (81.0, 5 * HOUR + 20), QUIET_WEEK), vec![], "said");
        // The next window gets its own warning.
        assert_eq!(bench.poll(8 * HOUR, (80.0, 10 * HOUR), QUIET_WEEK).len(), 1);
    }

    #[test]
    fn a_limit_the_reset_beats_is_not_worth_a_word() {
        assert_eq!(Bench::new().poll(4 * HOUR, (75.0, 5 * HOUR), QUIET_WEEK), vec![]);
    }

    #[test]
    fn a_spent_limit_is_announced_when_it_comes_back() {
        let mut bench = Bench::new();
        assert_eq!(bench.poll(4 * HOUR, (100.0, 5 * HOUR), QUIET_WEEK), vec![]);
        assert_eq!(
            bench.poll(5 * HOUR + 5, (0.0, 10 * HOUR), QUIET_WEEK),
            vec![(LANE_SESSION, Alert::Back)]
        );
        assert_eq!(bench.poll(5 * HOUR + 60, (1.0, 10 * HOUR), QUIET_WEEK), vec![]);
    }

    #[test]
    fn a_fresh_session_under_a_spent_week_is_not_back() {
        let mut bench = Bench::new();
        let week = 80 * HOUR;
        assert_eq!(bench.poll(4 * HOUR, (100.0, 5 * HOUR), (100.0, week)), vec![]);
        assert_eq!(bench.poll(5 * HOUR + 5, (0.0, 10 * HOUR), (100.0, week)), vec![]);
        assert_eq!(
            bench.poll(week + 5, (0.0, week + 5 * HOUR), (0.0, week + 168 * HOUR)),
            vec![(LANE_WEEKLY, Alert::Back)]
        );
    }
}
