use serde::{Deserialize, Serialize};

/// Coarse-grained reactive state domains broadcast over `/api/downloads/updates`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateDomain {
    Library,
    Playlists,
    Curation,
    Mixes,
    Discovery,
    Settings,
    Notifications,
}

impl StateDomain {
    pub const ALL: [StateDomain; 7] = [
        StateDomain::Library,
        StateDomain::Playlists,
        StateDomain::Curation,
        StateDomain::Mixes,
        StateDomain::Discovery,
        StateDomain::Settings,
        StateDomain::Notifications,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            StateDomain::Library => "library",
            StateDomain::Playlists => "playlists",
            StateDomain::Curation => "curation",
            StateDomain::Mixes => "mixes",
            StateDomain::Discovery => "discovery",
            StateDomain::Settings => "settings",
            StateDomain::Notifications => "notifications",
        }
    }

    pub fn from_str_name(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "library" => Some(StateDomain::Library),
            "playlists" => Some(StateDomain::Playlists),
            "curation" => Some(StateDomain::Curation),
            "mixes" => Some(StateDomain::Mixes),
            "discovery" => Some(StateDomain::Discovery),
            "settings" => Some(StateDomain::Settings),
            "notifications" => Some(StateDomain::Notifications),
            _ => None,
        }
    }
}

/// Monotonic per-domain revision counters for a user session within a server epoch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainRevisions {
    #[serde(default)]
    pub library: u64,
    #[serde(default)]
    pub playlists: u64,
    #[serde(default)]
    pub curation: u64,
    #[serde(default)]
    pub mixes: u64,
    #[serde(default)]
    pub discovery: u64,
    #[serde(default)]
    pub settings: u64,
    #[serde(default)]
    pub notifications: u64,
}

impl DomainRevisions {
    pub const fn get(&self, domain: StateDomain) -> u64 {
        match domain {
            StateDomain::Library => self.library,
            StateDomain::Playlists => self.playlists,
            StateDomain::Curation => self.curation,
            StateDomain::Mixes => self.mixes,
            StateDomain::Discovery => self.discovery,
            StateDomain::Settings => self.settings,
            StateDomain::Notifications => self.notifications,
        }
    }

    pub fn set(&mut self, domain: StateDomain, rev: u64) {
        match domain {
            StateDomain::Library => self.library = rev,
            StateDomain::Playlists => self.playlists = rev,
            StateDomain::Curation => self.curation = rev,
            StateDomain::Mixes => self.mixes = rev,
            StateDomain::Discovery => self.discovery = rev,
            StateDomain::Settings => self.settings = rev,
            StateDomain::Notifications => self.notifications = rev,
        }
    }

    pub fn bump(&mut self, domain: StateDomain) -> u64 {
        let next = self.get(domain).saturating_add(1);
        self.set(domain, next);
        next
    }

    pub fn merge_max(&mut self, other: DomainRevisions) {
        for domain in StateDomain::ALL {
            let max_rev = self.get(domain).max(other.get(domain));
            self.set(domain, max_rev);
        }
    }

    /// Returns every domain whose revision in `other` differs from `self`.
    pub fn diff_domains(&self, other: &DomainRevisions) -> Vec<StateDomain> {
        StateDomain::ALL
            .into_iter()
            .filter(|&d| self.get(d) != other.get(d))
            .collect()
    }

    /// Returns every domain whose revision in `newer` strictly exceeds `self`.
    pub fn advanced_domains(&self, newer: &DomainRevisions) -> Vec<StateDomain> {
        StateDomain::ALL
            .into_iter()
            .filter(|&d| newer.get(d) > self.get(d))
            .collect()
    }
}

/// Fine-grained curation patch pushed immediately to connected clients so star, rating, keep,
/// and drop states converge across devices without waiting for a full library refetch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurationPatch {
    pub song_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred: Option<bool>,
    /// Rating from 0 (cleared) to 5; `None` means rating was not changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_revisions_get_set_bump_and_diff() {
        let mut a = DomainRevisions::default();
        assert_eq!(a.get(StateDomain::Library), 0);
        assert_eq!(a.bump(StateDomain::Library), 1);
        assert_eq!(a.bump(StateDomain::Mixes), 1);
        assert_eq!(a.bump(StateDomain::Mixes), 2);

        let mut b = a;
        b.set(StateDomain::Playlists, 3);
        b.set(StateDomain::Settings, 1);
        b.set(StateDomain::Notifications, 4);

        assert_eq!(
            a.diff_domains(&b),
            vec![
                StateDomain::Playlists,
                StateDomain::Settings,
                StateDomain::Notifications
            ]
        );
        assert_eq!(
            a.advanced_domains(&b),
            vec![
                StateDomain::Playlists,
                StateDomain::Settings,
                StateDomain::Notifications
            ]
        );
        assert!(b.advanced_domains(&a).is_empty());
        assert_eq!(
            StateDomain::from_str_name("notifications"),
            Some(StateDomain::Notifications)
        );
        assert_eq!(StateDomain::Notifications.as_str(), "notifications");

        a.merge_max(b);
        assert_eq!(a, b);
    }

    #[test]
    fn curation_patch_round_trips_sparse_fields() {
        let patch = CurationPatch {
            song_id: "song-42".into(),
            starred: Some(true),
            rating: None,
            dropped: None,
            kept: Some(true),
        };
        let json = serde_json::to_value(&patch).unwrap();
        assert_eq!(json["song_id"], "song-42");
        assert_eq!(json["starred"], true);
        assert_eq!(json["kept"], true);
        assert!(json.get("rating").is_none());
        assert!(json.get("dropped").is_none());
        let parsed: CurationPatch = serde_json::from_value(json).unwrap();
        assert_eq!(parsed, patch);
    }
}
