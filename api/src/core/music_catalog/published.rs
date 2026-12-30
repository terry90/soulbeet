//! What the publisher offers, and what it takes back.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use soulbeet::local_catalog::manifest::{Generation, ManifestError};
use tracing::{info, warn};

use super::download::Signed;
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
        let Ok(source) = self.source() else {
            return;
        };
        if !self.is_wanted().await {
            return;
        }
        let saved = lock(&self.published).clone();
        if let Ok(signed) = source.verified(saved.manifest.into_bytes(), saved.signature) {
            *lock(&self.offered) = Some(signed).filter(|signed| self.is_news(signed));
            let looked_at = self.setting(keys::CATALOG_CHECKED_AT).await.ok().flatten();
            *lock(&self.looked_at) = looked_at.and_then(|at| at.parse().ok());
        }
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

    /// Asks for the published catalog, and offers it when it is newer than what is here.
    pub(super) async fn look(&self) -> Result<Option<Signed>, Trouble> {
        // Its disk can be there by now.
        self.open_named().await;
        let signed = self.ask().await?;
        let news = Some(signed).filter(|signed| self.is_news(signed));
        *lock(&self.offered) = news.clone();
        let now = chrono::Utc::now().timestamp();
        *lock(&self.looked_at) = Some(now);
        AppConfig::set_in(&self.db, keys::CATALOG_CHECKED_AT, &now.to_string())
            .await
            .map_err(Trouble::Database)?;
        match &news {
            Some(signed) => self.plan(signed.manifest.generation).await?,
            None => {
                self.forget_download_failure().await?;
                self.discard_staged().await?;
            }
        }
        Ok(news)
    }

    fn is_news(&self, signed: &Signed) -> bool {
        let generation = signed.manifest.generation;
        // One that was gone back from is still here, and is not news.
        let here = (self.active().into_iter().chain(self.previous())).map(|s| s.generation);
        here.max().is_none_or(|here| generation > here) && !self.withdrawn().contains(&generation)
    }

    /// Stops using what was withdrawn. The other copy takes over, else MusicBrainz is asked.
    pub(super) async fn leave_withdrawn(&self) -> Result<(), Trouble> {
        let withdrawn = self.withdrawn();
        let is_good = |s: &Arc<Snapshot>| !withdrawn.contains(&s.generation);
        let (active, previous) = (self.active(), self.previous());
        if active.iter().chain(&previous).all(is_good) {
            return Ok(());
        }
        if let Some(bad) = active.filter(|active| !is_good(active)) {
            let mut other = previous.filter(is_good);
            if let Some(found) = &other {
                if let Err(e) = self.probe(found.path()).await {
                    warn!("The music catalog {} cannot be used: {e}", found.generation);
                    other = None;
                }
            }
            match other {
                Some(other) => {
                    info!(
                        "{} was withdrawn, using {}",
                        bad.generation, other.generation
                    );
                    self.activate(other).await?;
                }
                None => {
                    info!("The music catalog {} was withdrawn", bad.generation);
                    self.deactivate().await?;
                }
            }
            let about = serde_json::to_string(&bad.about).expect("a snapshot is plain data");
            AppConfig::set_in(&self.db, keys::CATALOG_WITHDRAWN, &about)
                .await
                .map_err(Trouble::Database)?;
        }
        self.keep_only_active().await?;
        self.sweep().await;
        Ok(())
    }
}
