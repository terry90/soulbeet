//! What an administrator sees of the optional music catalog kept on the server.

use serde::{Deserialize, Serialize};

use crate::failure::Failure;

/// Free on top of what an install writes, so that the disk is never filled to the brim.
pub const CATALOG_RESERVE_BYTES: u64 = 2_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSnapshot {
    pub generation: String,
    /// Day up to which it knows new music, YYYY-MM-DD.
    pub source_date: String,
    pub installed_bytes: u64,
}

/// What an install or update would cost, measured on the volume that holds the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogOffer {
    pub snapshot: CatalogSnapshot,
    pub transfer_bytes: u64,
    /// On top of what is on the disk now, reserve included.
    pub needed_bytes: u64,
    pub free_bytes: u64,
    /// The installed catalog is removed first, as there is no room for both.
    #[serde(default)]
    pub replaces_first: bool,
    /// Download of a whole catalog, which comes four times a year.
    #[serde(default)]
    pub quarterly_bytes: Option<u64>,
    /// Download in the months between, None while nothing was published in one.
    #[serde(default)]
    pub monthly_bytes: Option<u64>,
}

impl CatalogOffer {
    /// None when it fits.
    pub fn shortfall(&self) -> Option<u64> {
        (self.needed_bytes.checked_sub(self.free_bytes)).filter(|short| *short > 0)
    }

    /// What is missing for a later update next to this catalog once it is installed. None when
    /// there is room.
    pub fn update_shortfall(&self) -> Option<u64> {
        let both = self.needed_bytes + self.snapshot.installed_bytes;
        (both.checked_sub(self.free_bytes)).filter(|short| *short > 0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogStep {
    Downloading,
    Checking,
    Activating,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogRun {
    pub step: CatalogStep,
    pub generation: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub is_stopping: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogStatus {
    pub active: Option<CatalogSnapshot>,
    /// The one to go back to.
    pub previous: Option<CatalogSnapshot>,
    /// A newer one, or the first one.
    pub offer: Option<CatalogOffer>,
    pub run: Option<CatalogRun>,
    pub last_failure: Option<Failure>,
    /// Unix seconds.
    pub checked_at: Option<i64>,
    pub updates_itself: bool,
    /// Unix seconds at which the offer is installed without being asked for.
    #[serde(default)]
    pub starts_at: Option<i64>,
    /// Whether an update may remove the installed catalog first when there is no room for both.
    #[serde(default)]
    pub may_replace_first: bool,
    /// Was in use until its publisher withdrew it.
    #[serde(default)]
    pub withdrawn: Option<CatalogSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogControl {
    Check,
    /// Installs or updates to the offered one.
    Install,
    /// Stops an installation, or dismisses what is told about the last one.
    Cancel,
    GoBack,
    Remove,
    UpdateItself(bool),
    ReplaceFirst(bool),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_install_that_fits_exactly_is_not_short() {
        let offer = |free_bytes| CatalogOffer {
            snapshot: CatalogSnapshot {
                generation: "20261230-002619-1".into(),
                source_date: "2026-12-30".into(),
                installed_bytes: 6,
            },
            transfer_bytes: 3,
            needed_bytes: 8,
            free_bytes,
            replaces_first: false,
            quarterly_bytes: None,
            monthly_bytes: None,
        };
        assert_eq!(offer(8).shortfall(), None);
        assert_eq!(offer(9).shortfall(), None);
        assert_eq!(offer(5).shortfall(), Some(3));
        assert_eq!(offer(14).update_shortfall(), None);
        assert_eq!(offer(9).update_shortfall(), Some(5));
    }
}
