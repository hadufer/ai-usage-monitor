//! What earlier polls read: weekly use over the last seven days, one reading an
//! hour, for the curve in the panel, and the last answer, for the next start.
//! Kept next to the settings file and never sent anywhere.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::diagnose;
use crate::models::AppUsageData;

const HOUR: u64 = 3600;
const SPAN: u64 = 7 * 24 * HOUR;

const HISTORY_FILE: &str = "history.json";
const LAST_FILE: &str = "last-usage.json";

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
struct Reading {
    /// Unix seconds.
    at: u64,
    used: f64,
}

/// Readings per account, oldest first.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct History(BTreeMap<String, Vec<Reading>>);

fn path(file: &str) -> PathBuf {
    crate::window::settings_path().with_file_name(file)
}

/// `None` when the file is missing or damaged: there is nothing in either that
/// the next polls do not bring back.
fn read<T: DeserializeOwned>(file: &str) -> Option<T> {
    serde_json::from_str(&std::fs::read_to_string(path(file)).ok()?).ok()
}

fn write(file: &str, content: &impl Serialize) {
    let written = serde_json::to_string(content)
        .map_err(std::io::Error::from)
        .and_then(|json| std::fs::write(path(file), json));
    if let Err(error) = written {
        diagnose::log_error(&format!("unable to write {file}"), error);
    }
}

/// The last answer, with the account it is about.
pub fn save_last(account: &str, data: &AppUsageData) {
    write(LAST_FILE, &(account, data));
}

/// Something to show at once, since the first poll can be refused for minutes.
pub fn load_last(account: &str) -> Option<AppUsageData> {
    let (about, data): (String, AppUsageData) = read(LAST_FILE)?;
    data.restored(SystemTime::now()).filter(|_| about == account)
}

fn unix(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl History {
    pub fn load() -> Self {
        read(HISTORY_FILE).unwrap_or_default()
    }

    pub fn save(&self) {
        write(HISTORY_FILE, self);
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
