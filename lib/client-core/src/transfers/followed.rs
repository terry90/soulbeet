//! Songs that were asked for here. The news of one comes once, over the connection. After a break
//! the list says nothing of a song that ended meanwhile, so the server is asked what became of it.

use std::sync::Arc;

use reqwest::Client;
use serde_json::json;
use shared::download::{
    is_out_of_sight, AcquireAndPlayEvent, AcquireAndPlayStage, JobDiagnostics, RequestEnd,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::freshness::Freshness;
use tokio::sync::RwLock;

use super::connection::Feed;
use super::{transfer_refused, TransferEvent, TransfersInner};
use crate::error::CoreResult;
use crate::models::SoulbeetAuth;

/// A song that was asked for here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowedRequest {
    pub request_id: String,
    pub job_id: String,
    pub artist: String,
    pub title: String,
}

/// What the server recorded about downloads.
pub(super) struct Records {
    pub(super) http: Client,
    pub(super) url: String,
    pub(super) auth: Arc<RwLock<Option<SoulbeetAuth>>>,
}

impl Records {
    pub(super) async fn of(&self, job_id: &str) -> CoreResult<JobDiagnostics> {
        let asks = self.http.post(&self.url);
        let mut asks = asks.header("Accept", "application/json");
        if let Some(auth) = self.auth.read().await.as_ref() {
            let (name, value) = auth.header_name_and_value();
            asks = asks.header(name, value);
        }
        let answer = asks.json(&json!({ "job_id": job_id })).send().await?;
        let status = answer.status();
        if !status.is_success() {
            let body = answer.text().await.unwrap_or_default();
            return Err(transfer_refused(status.as_u16(), &body));
        }
        Ok(answer.json().await?)
    }
}

/// Asks once for each followed song that a complete list of the connection `gen` says nothing of.
pub(super) async fn ask_after_each_list(feed: &Feed, gen: u64, records: &Records) {
    let mut attempts = feed.attempts();
    while attempts.changed().await.is_ok() {
        for request in feed.out_of_sight().await {
            let recorded = records.of(&request.job_id).await;
            if let Err(error) = &recorded {
                tracing::warn!("What became of a song is not known ({})", error.kind());
            }
            feed.tell_end(gen, request, recorded.ok()).await;
        }
    }
}

impl TransfersInner {
    /// Follows a song until its end was heard of.
    pub(super) fn follow(&mut self, request: FollowedRequest) {
        (self.followed).retain(|known| known.request_id != request.request_id);
        self.followed.push(request);
    }

    pub(super) fn heard_of(&mut self, news: &AcquireAndPlayEvent) {
        let is_over = matches!(
            news.stage,
            AcquireAndPlayStage::Ready { .. }
                | AcquireAndPlayStage::NeedsManualChoice { .. }
                | AcquireAndPlayStage::Failed { .. }
        );
        self.unconfirmed.remove(&news.request_id);
        if is_over {
            (self.followed).retain(|request| request.request_id != news.request_id);
        }
    }

    /// The row of a song that is in the library, which nobody has to be told of again.
    fn put_finished(&mut self, request: &FollowedRequest, job: &JobDiagnostics) {
        let is_listed = (self.raw_rows.values())
            .any(|row| row.job_id.as_deref() == Some(request.job_id.as_str()));
        if !is_listed {
            let row = job.finished_row(&request.artist, &request.title);
            self.reported_imported.insert(row.item.clone());
            self.raw_rows.insert(row.item.clone(), row);
        }
    }
}

impl Feed {
    async fn out_of_sight(&self) -> Vec<FollowedRequest> {
        let list = self.inner.read().await;
        if list.watch.at(self.now()) != Freshness::Live {
            return Vec::new();
        }
        (list.followed.iter())
            .filter(|request| is_out_of_sight(&request.job_id, list.raw_rows.values()))
            .cloned()
            .collect()
    }

    /// Tells the news that was missed, as the server would have. A song whose end nobody knows
    /// stays followed, so the next list asks again.
    async fn tell_end(&self, gen: u64, request: FollowedRequest, job: Option<JobDiagnostics>) {
        let stage = match job.as_ref().and_then(JobDiagnostics::end) {
            Some(RequestEnd::Running) => Some(AcquireAndPlayStage::Acquiring {
                backend_id: String::new(),
                backend_name: String::new(),
                source: None,
                quality: None,
            }),
            // Without the id of the song: it is not played, its listener has gone on.
            Some(RequestEnd::InLibrary) => Some(AcquireAndPlayStage::Ready {
                navidrome_song_id: None,
                codec: None,
                is_lossy: false,
                already_owned: true,
                backend_id: None,
            }),
            Some(RequestEnd::NeedsSource) => Some(AcquireAndPlayStage::NeedsManualChoice {
                search_id: String::new(),
                results: Vec::new(),
                best_score: 0.0,
                threshold: 0.0,
            }),
            Some(RequestEnd::Failed(failure)) => Some(AcquireAndPlayStage::Failed {
                failure: failure.unwrap_or_else(ended_by_hand),
            }),
            None => None,
        };
        let news = stage.map(|stage| AcquireAndPlayEvent {
            request_id: request.request_id.clone(),
            artist: request.artist.clone(),
            title: request.title.clone(),
            recording_mbid: None,
            stage,
        });
        let change = |list: &mut TransfersInner, _| {
            if !list.followed.contains(&request) {
                return false;
            }
            let Some(news) = &news else {
                list.unconfirmed.insert(request.request_id.clone());
                return true;
            };
            let was_unconfirmed = list.unconfirmed.contains(&request.request_id);
            list.heard_of(news);
            if let (AcquireAndPlayStage::Ready { .. }, Some(job)) = (&news.stage, &job) {
                list.put_finished(&request, job);
            }
            // Everybody knows already that it goes on.
            was_unconfirmed || !matches!(news.stage, AcquireAndPlayStage::Acquiring { .. })
        };
        if self.change_as(gen, change).await == Some(true) {
            let news = match news {
                Some(news) => TransferEvent::AcquireAndPlay(news),
                None => TransferEvent::Unconfirmed(request),
            };
            self.pass_on(gen, news);
        }
    }
}

/// Without a failure on record, somebody stopped it or took it off the list.
fn ended_by_hand() -> Failure {
    Failure::new(
        FailureCode::TransferCancelled,
        Stage::Transfer,
        RetryAdvice::SameSourceLater,
        "",
    )
}
