//! Songs that were asked for here. The news of one comes once, over the connection. After a break
//! the list says nothing of a song that ended meanwhile, so the server is asked what became of it.

use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use serde_json::json;
use shared::download::{
    asks_again_after_ms, is_out_of_sight, AcquireAndPlayEvent, AcquireAndPlayStage, JobDiagnostics,
    JobEnd, LIVE_NEWS_MS,
};
use shared::failure::{is_from_a_proxy, Failure, FailureCode, RetryAdvice, Stage};
use shared::freshness::Freshness;
use shared::transfers::misses_in_library;
use tokio::sync::{watch, RwLock};

use super::connection::Feed;
use super::{transfer_refused, TransferEvent, TransfersInner};
use crate::error::{CoreError, CoreResult};
use crate::models::SoulbeetAuth;
use crate::sources::SourcesClient;

/// How many ends are remembered. A request is answered soon after its own.
const ENDS_KEPT: usize = 32;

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
    pub(super) sources: SourcesClient,
}

impl Records {
    /// What became of the request that started a job.
    async fn end_of(&self, job_id: &str) -> CoreResult<JobDiagnostics> {
        let job = self.of(job_id).await?;
        match &job.continued_by {
            Some(next) => self.of(next).await,
            None => Ok(job),
        }
    }

    pub(super) async fn of(&self, job_id: &str) -> CoreResult<JobDiagnostics> {
        let asks = self.http.post(&self.url);
        let mut asks = asks.header("Accept", "application/json");
        if let Some(auth) = self.auth.read().await.as_ref() {
            let (name, value) = auth.header_name_and_value();
            asks = asks.header(name, value);
        }
        let answer = asks.json(&json!({ "job_id": job_id })).send().await?;
        let status = answer.status();
        let body = answer.bytes().await?;
        if !status.is_success() {
            let body = String::from_utf8_lossy(&body);
            return Err(transfer_refused(status.as_u16(), &body));
        }
        Ok(serde_json::from_slice(&body)?)
    }
}

/// Asks after every complete list of the connection `gen` for each followed song it says nothing
/// of. Nothing is asked without a connection, nor said when it ends before the answer.
pub(super) async fn ask_after_each_list(feed: &Feed, gen: u64, records: &Records) {
    let mut lists = feed.lists.subscribe();
    while lists.changed().await.is_ok() {
        let mut told = feed.snapshot_tx.subscribe();
        tokio::select! {
            () = ask(feed, gen, records, lists.clone()) => {}
            _ = told.wait_for(|told| !told.connected) => {}
        }
    }
}

/// Asks again for the songs the server gave no answer for, until all are answered or in sight, or
/// a newer list came.
async fn ask(feed: &Feed, gen: u64, records: &Records, mut lists: watch::Receiver<u64>) {
    let mut open = feed.out_of_sight().await;
    for repeats in 0.. {
        let mut done = Vec::new();
        for request in std::mem::take(&mut open) {
            let recorded = records.end_of(&request.job_id).await;
            if let Err(error) = &recorded {
                tracing::warn!("What became of a song is not known ({})", error.kind());
                if !is_answer(error) {
                    open.push(request);
                    continue;
                }
            }
            let job = recorded.ok();
            let end = job.as_ref().and_then(JobDiagnostics::end);
            if repeats > 0 && end == Some(JobEnd::InLibrary) {
                done.push((request, job));
            } else {
                feed.tell_end(gen, request, job).await;
            }
        }
        if !done.is_empty() {
            // Nothing was missed on this connection, so its own news may still be on the way.
            pause(LIVE_NEWS_MS).await;
            for (request, job) in done {
                feed.tell_end(gen, request, job).await;
            }
        }
        if open.is_empty() {
            return;
        }
        tokio::select! {
            () = pause(asks_again_after_ms(repeats)) => {}
            _ = lists.changed() => return,
        }
        let out_of_sight = feed.out_of_sight().await;
        open.retain(|request| out_of_sight.contains(request));
    }
}

async fn pause(ms: u32) {
    tokio::time::sleep(Duration::from_millis(ms.into())).await;
}

/// Whether the server itself could not tell. Otherwise it is asked again.
fn is_answer(error: &CoreError) -> bool {
    match error {
        CoreError::Http(_) => false,
        CoreError::ServerHttp { status, .. } => !is_from_a_proxy(*status),
        _ => true,
    }
}

impl TransfersInner {
    /// Follows a song until its end was heard of, which can be before the request was answered.
    pub(super) fn follow(&mut self, request: FollowedRequest) {
        if self.ended.contains(&request.request_id) {
            return;
        }
        (self.followed).retain(|known| known.request_id != request.request_id);
        self.followed.push(request);
    }

    pub(super) fn heard_of(&mut self, news: &AcquireAndPlayEvent) {
        if let AcquireAndPlayStage::Acquiring { job_id: Some(job), .. } = &news.stage {
            (self.followed.iter_mut())
                .filter(|request| request.request_id == news.request_id)
                .for_each(|request| request.job_id.clone_from(job));
        }
        let is_over = matches!(
            news.stage,
            AcquireAndPlayStage::Ready { .. }
                | AcquireAndPlayStage::NeedsManualChoice { .. }
                | AcquireAndPlayStage::Failed { .. }
        );
        self.unconfirmed.remove(&news.request_id);
        if is_over {
            (self.followed).retain(|request| request.request_id != news.request_id);
            self.ended.truncate(ENDS_KEPT - 1);
            self.ended.push_front(news.request_id.clone());
        }
    }

    /// The row of a song that was imported, which nobody has to be told of again.
    fn put_finished(&mut self, request: &FollowedRequest, job: &JobDiagnostics) {
        let is_listed =
            (self.raw_rows.values()).any(|row| row.job_id.as_deref() == Some(job.job_id.as_str()));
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
        if !list.connected || list.watch.at(self.now()) != Freshness::Live {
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
            Some(JobEnd::Running) => Some(AcquireAndPlayStage::Acquiring {
                backend_id: String::new(),
                backend_name: String::new(),
                source: None,
                quality: None,
                job_id: job.as_ref().map(|job| job.job_id.clone()),
            }),
            // Without the id of the song: it is not played, its listener has gone on.
            Some(JobEnd::InLibrary) => Some(AcquireAndPlayStage::Ready {
                navidrome_song_id: None,
                codec: None,
                is_lossy: false,
                already_owned: true,
                backend_id: None,
            }),
            Some(JobEnd::NeedsSource) => Some(AcquireAndPlayStage::NeedsManualChoice {
                search_id: String::new(),
                results: Vec::new(),
                best_score: 0.0,
                threshold: 0.0,
            }),
            Some(JobEnd::Failed(failure)) => Some(AcquireAndPlayStage::Failed {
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
            let is_imported = match &news.stage {
                AcquireAndPlayStage::Ready { .. } => true,
                AcquireAndPlayStage::Failed { failure } => misses_in_library(failure),
                _ => false,
            };
            match &job {
                Some(job) if is_imported => list.put_finished(&request, job),
                _ => {}
            }
            // Everybody knows already that it goes on under the job it had.
            was_unconfirmed
                || !matches!(&news.stage, AcquireAndPlayStage::Acquiring { job_id, .. }
                    if job_id.as_ref() == Some(&request.job_id))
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
