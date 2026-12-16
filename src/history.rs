//! Weekly use over the last seven days, one reading an hour, for the curve in
//! the panel. Kept next to the settings file and never sent anywhere.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::diagnose;

const HOUR: u64 = 3600;
const SPAN: u64 = 7 * 24 * HOUR;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Reading {
    /// Unix seconds.
    at: u64,
    used: f64,
}

/// Readings per account, oldest first.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct History(BTreeMap<String, Vec<Reading>>);

fn path() -> PathBuf {
    crate::window::settings_path().with_file_name("history.json")
}

fn unix(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl History {
    /// A missing or damaged file starts a new curve: there is nothing in it
    /// that a week of use does not bring back.
    pub fn load() -> Self {
        std::fs::read_to_string(path())
            .ok()
            .and_then(|content| serde_json::from_str(&content).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let written = serde_json::to_string(self)
            .map_err(std::io::Error::from)
            .and_then(|json| std::fs::write(path(), json));
        if let Err(error) = written {
            diagnose::log_error("unable to write the usage history", error);
        }
    }

    /// Adds the reading if this hour has none yet, and says whether it did.
    pub fn record(&mut self, account: &str, used: f64, now: SystemTime) -> bool {
        let at = unix(now);
        let this_hour = |reading: &Reading| reading.at / HOUR == at / HOUR;
        if self.0.get(account).and_then(|readings| readings.last()).is_some_and(this_hour) {
            return false;
        }
        self.0.entry(account.to_string()).or_default().push(Reading { at, used });
        // Readings from the future come from a clock that was set back.
        self.0.retain(|_, readings| {
            readings.retain(|reading| reading.at <= at && at - reading.at <= SPAN);
            !readings.is_empty()
        });
        true
    }

    /// The last seven days as (position, use), both fractions, ending on the
    /// `current` use if there is one. Empty until there is a line to draw.
    pub fn curve(&self, account: &str, current: Option<f64>, now: SystemTime) -> Vec<(f64, f64)> {
        let start = unix(now).saturating_sub(SPAN);
        let curve: Vec<(f64, f64)> = self
            .0
            .get(account)
            .into_iter()
            .flatten()
            .filter(|reading| (start..=start + SPAN).contains(&reading.at))
            .map(|reading| ((reading.at - start) as f64 / SPAN as f64, reading.used))
            .chain(current.map(|used| (1.0, used)))
            .map(|(position, used)| (position, used.clamp(0.0, 100.0) / 100.0))
            .collect();
        if curve.len() < 2 {
            return Vec::new();
        }
        curve
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(hours: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs((500_000 + hours) * HOUR)
    }

    #[test]
    fn one_reading_an_hour_for_seven_days() {
        let mut history = History::default();
        assert!(history.record("CL", 10.0, at(0)));
        assert!(!history.record("CL", 12.0, at(0) + Duration::from_secs(1800)));
        for hour in 1..=200 {
            history.record("CL", 20.0, at(hour));
        }
        assert_eq!(history.0["CL"].len(), 169, "both ends of the week included");
    }

    #[test]
    fn the_curve_ends_on_the_current_use() {
        let mut history = History::default();
        assert!(history.curve("CL", Some(5.0), at(0)).is_empty(), "a point is not a line");
        history.record("CL", 40.0, at(84));
        assert_eq!(history.curve("CL", Some(50.0), at(168)), vec![(0.5, 0.4), (1.0, 0.5)]);
        assert!(history.curve("CL work", None, at(168)).is_empty(), "accounts stay apart");
    }

    #[test]
    fn the_file_round_trips() {
        let mut history = History::default();
        history.record("CL", 40.0, at(1));
        let json = serde_json::to_string(&history).unwrap();
        let back: History = serde_json::from_str(&json).unwrap();
        assert_eq!(back.curve("CL", Some(41.0), at(2)).len(), 2);
    }
}
