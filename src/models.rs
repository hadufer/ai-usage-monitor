use crate::providers::ProviderId;
use std::time::SystemTime;

#[derive(Clone, Debug, Default)]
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
#[derive(Clone, Debug)]
pub struct ScopedUsage {
    pub label: String,
    pub section: UsageSection,
}

/// Paid use past the plan's limits, in the account's currency.
#[derive(Clone, Debug, PartialEq)]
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

#[derive(Clone, Debug, Default)]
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
#[derive(Clone, Debug)]
pub struct ProviderUsage {
    pub id: ProviderId,
    pub data: UsageData,
    pub read_at: SystemTime,
    /// Kept from an earlier poll, because the provider asked us to slow down.
    pub stale: bool,
}

/// What a single poll assembled, keyed by provider rather than by three named
/// fields: the poll loop, the UI state and the renderer all walk
/// [`crate::providers::PROVIDERS`] and ask this for each one in turn.
#[derive(Clone, Debug, Default)]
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
}
