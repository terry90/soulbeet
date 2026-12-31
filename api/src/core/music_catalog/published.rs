//! What the publisher offers, and what it takes back.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use soulbeet::local_catalog::manifest::{Generation, ManifestError};
use tracing::{info, warn};

use super::download::{Signed, Wanted};
use super::store::Kind;
use super::trouble::Trouble;
use super::{lock, Catalog, Snapshot};
use crate::models::app_config::{keys, AppConfig};

/// The newest manifest that was seen. Kept over restarts and removals, so that an older one never
/// brings back what was withdrawn.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Published {
    /// Each publisher counts on its own.
    address: String,
    issue: u64,
    withdrawn: Vec<Generation>,
    manifest: String,
    signature: String,
}

impl Catalog {
    pub(super) fn withdrawn(&self) -> Vec<Generation> {
        lock(&self.published).withdrawn.clone()
    }

    /// Reads what was seen before the restart. Asks nobody.
    pub(super) async fn remember_published(&self) {
        let Ok(source) = self.source() else {
            return;
        };
        let saved = self.setting(keys::CATALOG_PUBLISHED).await.ok().flatten();
        let saved = saved.and_then(|saved| serde_json::from_str::<Published>(&saved).ok());
        let Some(saved) = saved.filter(|saved| saved.address == source.address()) else {
            return;
        };
        // Whoever had a key that is not trusted any more could have numbered it sky-high.
        let signed = source.verified(saved.manifest.clone().into_bytes(), saved.signature.clone());
        if !matches!(
            signed,
            Err(Trouble::Manifest(
                ManifestError::Signature | ManifestError::UnknownKey
            ))
        ) {
            *lock(&self.published) = saved;
        }
    }

    /// Offers what was found before the restart.
    pub(super) async fn offer_remembered(&self) {
        if self.source().is_err() || !self.is_wanted().await {
            return;
        }
        self.offer_last_seen();
        let looked_at = self.setting(keys::CATALOG_CHECKED_AT).await.ok().flatten();
        *lock(&self.looked_at) = looked_at.and_then(|at| at.parse().ok());
    }

    /// Offers what the last manifest lists and is not here.
    pub(super) fn offer_last_seen(&self) {
        let last = self.last_seen();
        *lock(&self.offered) = last.filter(|signed| !self.news(signed).is_empty());
    }

    pub(super) fn last_seen(&self) -> Option<Signed> {
        let saved = lock(&self.published).clone();
        let source = self.source().ok()?;
        (source.verified(saved.manifest.into_bytes(), saved.signature)).ok()
    }

    /// Asks for the published manifest and obeys what it withdraws.
    pub(super) async fn ask(&self) -> Result<Signed, Trouble> {
        let source = self.source()?;
        let signed = self.halts().guard(source.manifest()).await?;
        if signed.manifest.issue < lock(&self.published).issue {
            return Err(Trouble::Outdated);
        }
        let published = Published {
            address: source.address().into(),
            issue: signed.manifest.issue,
            withdrawn: signed.manifest.withdrawn.clone(),
            manifest: String::from_utf8_lossy(&signed.bytes).into_owned(),
            signature: signed.signature.clone(),
        };
        let saved = serde_json::to_string(&published).expect("a manifest is plain data");
        *lock(&self.published) = published;
        AppConfig::set_in(&self.db, keys::CATALOG_PUBLISHED, &saved)
            .await
            .map_err(Trouble::Database)?;
        self.leave_withdrawn().await?;
        Ok(signed)
    }

    /// Asks for the published catalog, and offers what is newer than what is here: at least one
    /// file, the full catalog first.
    pub(super) async fn look(&self) -> Result<Option<Vec<Wanted>>, Trouble> {
        // Its disk can be there by now.
        self.open_named().await;
        let signed = self.ask().await?;
        let news = self.news(&signed);
        *lock(&self.offered) = Some(signed).filter(|_| !news.is_empty());
        let now = chrono::Utc::now().timestamp();
        *lock(&self.looked_at) = Some(now);
        AppConfig::set_in(&self.db, keys::CATALOG_CHECKED_AT, &now.to_string())
            .await
            .map_err(Trouble::Database)?;
        match news.first() {
            Some(first) => self.plan(first).await?,
            None => {
                self.forget_download_failure().await?;
                self.discard_staged().await?;
            }
        }
        Ok(Some(news).filter(|news| !news.is_empty()))
    }

    /// What `signed` lists that is newer than what is here, in the order to install it.
    pub(super) fn news(&self, signed: &Signed) -> Vec<Wanted> {
        let withdrawn = self.withdrawn();
        let wanted = |kind: Kind| {
            let listed = kind.listed_in(&signed.manifest)?;
            let is_good = !withdrawn.contains(&listed.generation);
            is_good.then(|| Wanted {
                kind,
                listed,
                signed: signed.clone(),
            })
        };
        let (active, previous) = (self.active(), self.previous());
        // One that was gone back from is still here, and is not news.
        let here = (active.iter().chain(&previous))
            .map(|s| s.generation())
            .max();
        let full =
            wanted(Kind::Full).filter(|w| here.is_none_or(|here| w.listed.generation > here));
        let additions = wanted(Kind::Additions).filter(|additions| {
            let of_active = active.as_ref().filter(|_| full.is_none());
            match of_active {
                None => full.is_some(),
                Some(active) => {
                    let has = active.additions.as_ref().map(|has| has.id.generation);
                    active.generation() == signed.manifest.generation
                        && has.is_none_or(|has| additions.listed.generation > has)
                }
            }
        });
        full.into_iter().chain(additions).collect()
    }

    /// Stops using what was withdrawn. The other copy takes over, else MusicBrainz is asked.
    pub(super) async fn leave_withdrawn(&self) -> Result<(), Trouble> {
        let withdrawn = self.withdrawn();
        let is_good = |s: &Arc<Snapshot>| !withdrawn.contains(&s.generation());
        if let Some(active) = self.active().filter(is_good) {
            let bad = (active.additions.as_ref()).filter(|a| withdrawn.contains(&a.id.generation));
            if let Some(bad) = bad {
                info!("The additions {} were withdrawn", bad.id.generation);
                self.leave_additions(&active).await?;
            }
        }
        let (active, previous) = (self.active(), self.previous());
        if active.iter().chain(&previous).all(is_good) {
            return Ok(());
        }
        if let Some(bad) = active.filter(|active| !is_good(active)) {
            let mut other = previous.filter(is_good);
            if let Some(found) = &other {
                if let Err(e) = self.probe(found.files()).await {
                    warn!(
                        "The music catalog {} cannot be used: {e}",
                        found.generation()
                    );
                    other = None;
                }
            }
            match other {
                Some(other) => {
                    info!(
                        "{} was withdrawn, using {}",
                        bad.generation(),
                        other.generation()
                    );
                    self.activate(other).await?;
                }
                None => {
                    info!("The music catalog {} was withdrawn", bad.generation());
                    self.deactivate().await?;
                }
            }
            let about = serde_json::to_string(&bad.about()).expect("a snapshot is plain data");
            AppConfig::set_in(&self.db, keys::CATALOG_WITHDRAWN, &about)
                .await
                .map_err(Trouble::Database)?;
        }
        self.keep_only_active().await?;
        self.sweep().await;
        Ok(())
    }
}
