use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::pace;
use crate::providers::ProviderId;
use crate::window;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UsageSection {
    pub percentage: f64,
    pub resets_at: Option<SystemTime>,
    /// Reported, but not started: it has no reset until the next use. Tells a
    /// real zero from a window nobody reported.
    pub idle: bool,
}

impl UsageSection {
    /// The figure to print: what was spent, or what is left of it. Never below
    /// zero, since a provider can report more than 100% spent.
    pub fn shown_percentage(&self, remaining: bool) -> f64 {
        if remaining {
            (100.0 - self.percentage).max(0.0)
        } else {
            self.percentage
        }
    }
}

/// A weekly limit that applies to one model rather than the whole plan. The
/// label is whatever the API calls the model, so a rename follows through.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScopedUsage {
    pub label: String,
    pub section: UsageSection,
}

/// Paid use past the plan's limits, in the account's currency.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExtraUsage {
    pub used: f64,
    /// `None` when no monthly cap is set.
    pub limit: Option<f64>,
    pub currency: String,
    pub decimals: usize,
}

impl ExtraUsage {
    pub fn text(&self) -> String {
        let decimals = self.decimals;
        let used = format!("{:.decimals$}", self.used);
        match self.limit {
            Some(limit) => format!("{used} / {limit:.decimals$} {}", self.currency),
            None => format!("{used} {}", self.currency),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UsageData {
    pub session: UsageSection,
    /// The provider answered, and this plan has no 5-hour window: not the same
    /// as one that has not started yet.
    pub session_absent: bool,
    pub weekly: UsageSection,
    pub scoped: Option<ScopedUsage>,
    pub extra: Option<ExtraUsage>,
}

/// One provider's usage, as handed around by the poll loop and the renderer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProviderUsage {
    pub id: ProviderId,
    pub data: UsageData,
    pub read_at: SystemTime,
    /// Kept from an earlier poll or an earlier run, because the provider asked us
    /// to slow down.
    pub stale: bool,
}

/// What a single poll assembled, keyed by provider rather than by three named
/// fields: the poll loop, the UI state and the renderer all walk
/// [`crate::providers::PROVIDERS`] and ask this for each one in turn.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AppUsageData {
    entries: Vec<ProviderUsage>,
}

impl AppUsageData {
    pub fn get(&self, id: ProviderId) -> Option<&UsageData> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| &entry.data)
    }

    pub fn set(&mut self, id: ProviderId, data: UsageData) {
        self.entries.retain(|entry| entry.id != id);
        self.entries.push(ProviderUsage {
            id,
            data,
            read_at: SystemTime::now(),
            stale: false,
        });
    }

    /// Carries over what `previous` knew about a provider. Says whether it knew
    /// anything.
    pub fn keep(&mut self, id: ProviderId, previous: &AppUsageData) -> bool {
        let kept = previous.entries.iter().find(|entry| entry.id == id);
        self.entries.extend(kept.map(|entry| ProviderUsage {
            stale: true,
            ..entry.clone()
        }));
        kept.is_some()
    }

    /// What an earlier run read and can still be shown. A window that has reset
    /// since, or had the time to, says nothing about the current one.
    pub fn restored(mut self, now: SystemTime) -> Option<Self> {
        self.entries.retain_mut(|entry| {
            entry.stale = true;
            let age = now.duration_since(entry.read_at).unwrap_or(Duration::MAX);
            let over = |section: &UsageSection, window: Duration| match section.resets_at {
                Some(reset) => reset <= now,
                None => age >= window,
            };
            let data = &mut entry.data;
            if over(&data.session, pace::SESSION_WINDOW) {
                data.session = UsageSection::default();
            }
            if over(&data.weekly, pace::WEEKLY_WINDOW) {
                data.weekly = UsageSection::default();
            }
            data.scoped = data
                .scoped
                .take()
                .filter(|scoped| !over(&scoped.section, pace::WEEKLY_WINDOW));
            window::reported(&data.session) || window::reported(&data.weekly)
        });
        (!self.is_empty()).then_some(self)
    }

    /// Age of what is on screen: the oldest reading, so that a fresh provider
    /// does not vouch for a stale one.
    pub fn read_at(&self) -> Option<SystemTime> {
        self.entries.iter().map(|entry| entry.read_at).min()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &ProviderUsage> {
        self.entries.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_percentage_is_spent_or_left() {
        let at = |percentage| UsageSection {
            percentage,
            ..Default::default()
        };
        assert_eq!(at(62.0).shown_percentage(false), 62.0);
        assert_eq!(at(62.0).shown_percentage(true), 38.0);
        assert_eq!(at(104.0).shown_percentage(true), 0.0, "overspent is nothing left");
    }

    #[test]
    fn an_earlier_run_is_shown_only_for_windows_still_running() {
        const HOUR: Duration = Duration::from_secs(3600);
        let start = SystemTime::now();
        let section = |percentage: f64, hours: u32| UsageSection {
            percentage,
            resets_at: Some(start + HOUR * hours),
            ..Default::default()
        };
        let restored = |session: UsageSection, later: Duration| {
            let mut data = AppUsageData::default();
            let weekly = section(38.0, 48);
            let scoped = Some(ScopedUsage { label: "Fable".into(), section: section(9.0, 48) });
            let usage = UsageData { session, weekly, scoped, ..Default::default() };
            data.set(ProviderId::ClaudeCode, usage);
            let json = serde_json::to_string(&data).unwrap();
            let back: AppUsageData = serde_json::from_str(&json).unwrap();
            assert_eq!(back.read_at(), data.read_at(), "shown at its own age");
            back.restored(start + later)
        };

        let soon = restored(section(87.0, 3), HOUR).unwrap();
        assert!(soon.iter().all(|entry| entry.stale));
        let soon = soon.get(ProviderId::ClaudeCode).unwrap();
        assert_eq!((soon.session.percentage, soon.weekly.percentage), (87.0, 38.0));
        assert!(soon.scoped.is_some());

        let next_day = restored(section(87.0, 3), HOUR * 24).unwrap();
        let next_day = next_day.get(ProviderId::ClaudeCode).unwrap();
        assert!(!window::reported(&next_day.session), "over, and nothing known of the next");
        assert_eq!(next_day.weekly.percentage, 38.0);

        let idle = || UsageSection { idle: true, ..Default::default() };
        let session_at = |later| {
            let data = restored(idle(), later).unwrap();
            window::reported(&data.get(ProviderId::ClaudeCode).unwrap().session)
        };
        assert!(session_at(HOUR));
        assert!(!session_at(HOUR * 6), "it may have started since");

        assert!(restored(section(87.0, 3), HOUR * 72).is_none());
    }
}
