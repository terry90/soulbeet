use serde::{Deserialize, Serialize};

use crate::client::DeleteGuardPreview;
use crate::download::MatchChoices;

/// Default cap when starting a backfill across all missing items from an audit.
pub const DEFAULT_BACKFILL_LIMIT: usize = 100;
/// Hard cap on tracks processed in one background backfill job.
pub const MAX_BACKFILL_LIMIT: usize = 500;
/// Most existing files one replacement review lists.
pub const MAX_REPLACEMENT_REVIEW: usize = 2_000;
/// Maximum number of tracks allowed in a single batch duplicate preview or delete call.
pub const MAX_DUPLICATE_DELETE_BATCH: usize = 50;

fn default_backfill_limit() -> usize {
    DEFAULT_BACKFILL_LIMIT
}

// --- Library Health Audit ---

/// Summary of one library folder included in a health scan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditedFolderSummary {
    pub folder_id: String,
    pub name: String,
    pub exists: bool,
    /// Populated only for admins; never exposed to regular listeners.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Counts of every issue category discovered during a library health scan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryAuditSummary {
    pub total_songs_in_navidrome: usize,
    pub total_audio_files_on_disk: usize,
    pub untracked_on_disk: usize,
    pub missing_in_navidrome: usize,
    pub split_albums: usize,
    pub missing_mbids: usize,
    pub missing_cover_art: usize,
    pub missing_lyrics: usize,
}

/// An audio file sitting in a library folder that has not been added to the music library yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UntrackedFileItem {
    pub filename: String,
    pub relative_path: String,
    pub folder_id: String,
    pub folder_name: String,
}

/// A library entry whose backing audio file is missing or unreadable on storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingTrackItem {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
}

/// An album whose tracks are split across multiple library folders or libraries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitAlbumItem {
    pub album: String,
    pub artist: String,
    pub folders: Vec<String>,
    pub folder_names: Vec<String>,
    pub track_count: usize,
}

/// A track that does not yet have a verified MusicBrainz recording match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingMatchItem {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
}

/// An album folder missing cover art.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingCoverArtItem {
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    pub folder_id: String,
    pub folder_name: String,
    pub track_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_song_id: Option<String>,
}

/// A track missing local lyrics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingLyricsItem {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
}

/// Full read-only report returned by `POST /api/library-care/audit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryAuditReport {
    pub audited_at: String,
    pub sample_limit: usize,
    pub folders_audited: Vec<AuditedFolderSummary>,
    pub summary: LibraryAuditSummary,
    pub truncated: bool,
    pub untracked_on_disk: Vec<UntrackedFileItem>,
    pub missing_in_navidrome: Vec<MissingTrackItem>,
    pub split_albums: Vec<SplitAlbumItem>,
    pub missing_mbids: Vec<MissingMatchItem>,
    pub missing_cover_art: Vec<MissingCoverArtItem>,
    pub missing_lyrics: Vec<MissingLyricsItem>,
}

// --- Artwork & Lyrics Backfill ---

/// Which tracks a Library Care backfill targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CareTrackSelection {
    Songs {
        song_ids: Vec<String>,
    },
    Album {
        album_id: String,
    },
    AllMissingFromAudit {
        #[serde(default)]
        folder_id: Option<String>,
        #[serde(default = "default_backfill_limit")]
        limit: usize,
    },
}

/// Request payload for backfill preview (`dry_run`) and background backfill start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackfillRequest {
    pub selection: CareTrackSelection,
    pub artwork: bool,
    pub lyrics: bool,
    /// Only a preview reads this. Replacing files takes a [`ReplacementConfirmation`], so a start
    /// with it set is refused.
    #[serde(default)]
    pub overwrite: bool,
}

/// Outcome for artwork or lyrics on a single track during preview or backfill execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackfillItemStatus {
    AlreadyPresent,
    WouldWrite,
    Written,
    NotFound,
    Skipped,
    Error,
}

/// Per-track summary shown in backfill preview tables and live progress feeds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackfillEntrySummary {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork_status: Option<BackfillItemStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lyrics_status: Option<BackfillItemStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_lyrics: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Dry-run preview response returned by `POST /api/library-care/backfill/preview`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackfillPreviewReport {
    pub total_matching: usize,
    pub previewed_count: usize,
    pub would_write_artwork: usize,
    pub would_write_lyrics: usize,
    pub already_present: usize,
    pub not_found: usize,
    pub errors: usize,
    pub entries: Vec<BackfillEntrySummary>,
}

/// Lifecycle state of a user's background artwork/lyrics backfill job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackfillJobState {
    Running,
    Scanning,
    Completed,
    Cancelled,
    Failed,
}

impl BackfillJobState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Cancelled | Self::Failed)
    }
}

/// Live status of a user's background artwork/lyrics backfill job, returned over HTTP and
/// pushed over WebSocket as `DownloadEvent::LibraryCareProgress`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackfillJobStatus {
    pub job_id: String,
    pub state: BackfillJobState,
    pub total: usize,
    pub processed: usize,
    pub artwork_written: usize,
    pub lyrics_written: usize,
    pub skipped: usize,
    pub not_found: usize,
    pub errors: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(default)]
    pub recent_entries: Vec<BackfillEntrySummary>,
    /// What this run looks for.
    #[serde(default)]
    pub artwork: bool,
    #[serde(default)]
    pub lyrics: bool,
    /// The run replaces reviewed files instead of adding missing ones.
    #[serde(default)]
    pub replacing: bool,
    /// The listener asked to stop and the current song is still being finished.
    #[serde(default)]
    pub stopping: bool,
    #[serde(default)]
    pub artwork_not_found: usize,
    #[serde(default)]
    pub lyrics_not_found: usize,
    /// Songs with something missing that no run has looked up yet, left for the next one.
    #[serde(default)]
    pub waiting: usize,
    /// Reviewed files that changed after the review and were left alone.
    #[serde(default)]
    pub kept_changed: usize,
    /// Reviewed files that are at least as good as what was found, so they were left alone.
    #[serde(default)]
    pub kept_better: usize,
    /// Every song with a miss or a failed lookup, sent once the run ends. A cover that several
    /// songs share is named once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missed: Vec<BackfillEntrySummary>,
}

// --- Reviewed Replacement of Existing Covers & Lyrics ---

/// What a file in a Library Care run holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CareAsset {
    Artwork,
    Lyrics,
}

/// Asks for the exact existing files that could be replaced.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacementReviewRequest {
    #[serde(default)]
    pub folder_id: Option<String>,
    pub artwork: bool,
    pub lyrics: bool,
    /// How many files of the whole list to pass over, for the part after the last one read.
    #[serde(default)]
    pub offset: usize,
}

/// One existing file in a replacement review. A cover carries its album, lyrics their song.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacementFile {
    /// Names the file inside its review only.
    pub file_id: String,
    pub asset: CareAsset,
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub file_name: String,
    /// What tells this file from others with the same title and artist, such as the disc's folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<String>,
}

/// The files a listener is about to look at. The server keeps where they are and what they were.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacementReview {
    /// Absent when nothing can be replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_id: Option<String>,
    pub expires_in_secs: u64,
    pub files: Vec<ReplacementFile>,
    /// All existing files in scope, more than `files` only past [`MAX_REPLACEMENT_REVIEW`].
    pub total: usize,
    /// How many of them come before `files`.
    #[serde(default)]
    pub offset: usize,
    /// Files left out because their storage cannot replace a file safely.
    #[serde(default)]
    pub unsupported: usize,
}

/// The files picked from one review, the only way to replace anything. Works once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplacementConfirmation {
    pub review_id: String,
    pub file_ids: Vec<String>,
}

// --- Duplicate Finder & Safe Batch Delete Guard ---

/// One copy inside a duplicate track group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateCopyView {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size_bytes: Option<u64>,
    pub starred: bool,
    pub rating: u8,
    pub play_count: u64,
    pub is_lossless: bool,
    pub is_own_folder: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_label: Option<String>,
}

/// Group of duplicate copies sharing the same normalized artist and title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateGroupView {
    pub group_key: String,
    pub artist: String,
    pub title: String,
    pub same_recording: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended_keep_song_id: Option<String>,
    pub copies: Vec<DuplicateCopyView>,
}

/// A clear quality difference, shared by automatic selection and its live review.
/// A missing bitrate is represented by zero.
pub fn clearly_lower_quality(
    format: &str,
    rate: u32,
    better_format: &str,
    better_rate: u32,
) -> bool {
    crate::download::is_lossy_format(format)
        && (crate::download::is_lossless_format(better_format)
            || (format.eq_ignore_ascii_case(better_format) && rate > 0 && rate < better_rate))
}

impl DuplicateGroupView {
    /// Only automate clear quality differences. File size, stars and play count
    /// can break ranking ties, but do not make a recording lower quality.
    pub fn lower_quality_copies(&self) -> impl Iterator<Item = &DuplicateCopyView> {
        let keeper = self.copies.iter().find(|copy| {
            self.same_recording == Some(true)
                && copy.is_own_folder
                && self.recommended_keep_song_id.as_deref() == Some(copy.song_id.as_str())
        });
        self.copies.iter().filter(move |copy| {
            let Some(best) = keeper else { return false };
            copy.is_own_folder
                && copy.song_id != best.song_id
                && clearly_lower_quality(
                    copy.format.as_deref().unwrap_or_default(),
                    copy.bitrate_kbps.unwrap_or_default(),
                    best.format.as_deref().unwrap_or_default(),
                    best.bitrate_kbps.unwrap_or_default(),
                )
        })
    }
}

/// Automatic selections depend on a specific higher-quality copy. A listener
/// checking an individual box makes an independent selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateSelection {
    pub song_id: String,
    pub keep_song_id: Option<String>,
}

/// Duplicate scan report returned by `GET /api/library-care/duplicates`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicatesReport {
    pub total_groups: usize,
    pub total_extra_copies: usize,
    pub groups: Vec<DuplicateGroupView>,
}

/// Delete Guard preview row for one selected duplicate copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchDeletePreviewItem {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    pub file_size_bytes: u64,
    pub guard: DeleteGuardPreview,
}

/// The exact set marked for removal, bound to one listener's review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchDeleteConfirmation {
    pub review_id: String,
    pub song_ids: Vec<String>,
}

/// Multi-Listener Delete Guard preview across a batch of selected duplicates.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchDeletePreview {
    pub entries: Vec<BatchDeletePreviewItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmation: Option<BatchDeleteConfirmation>,
    pub deletable_count: usize,
    pub protected_count: usize,
    pub blocked_count: usize,
    pub reclaimable_bytes: u64,
}

/// Outcome for one track inside a duplicate batch deletion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchDeleteOutcomeKind {
    Deleted,
    Protected,
    Blocked,
}

/// Per-track execution result inside [`BatchDeleteResult`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchDeleteItemResult {
    pub song_id: String,
    pub outcome: BatchDeleteOutcomeKind,
    pub message: String,
}

/// Summary returned by `POST /api/library-care/duplicates/execute-delete`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchDeleteResult {
    pub deleted_count: usize,
    pub protected_count: usize,
    pub blocked_count: usize,
    pub reclaimed_bytes: u64,
    pub entries: Vec<BatchDeleteItemResult>,
    pub message: String,
}

// --- Low-Bitrate & Format Finder ---

/// Filter and pagination request for `POST /api/library-care/low-bitrate`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LowBitrateQuery {
    #[serde(default)]
    pub folder_id: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub max_bitrate_kbps: Option<u32>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// One low-bitrate or lossy track row with lossless upgrade eligibility.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LowBitrateTrackItem {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    pub format: String,
    pub bitrate_kbps: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording_mbid: Option<String>,
    pub has_musicbrainz_match: bool,
    pub is_own_folder: bool,
    pub archival_eligible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_upgrade_status: Option<String>,
}

/// Paginated low-bitrate tracks returned by `POST /api/library-care/low-bitrate`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LowBitrateReport {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub items: Vec<LowBitrateTrackItem>,
}

// --- Track Inspect & Retag / Rematch ---

/// Clean listener-safe track inspection summary returned by `GET /api/library-care/inspect/{song_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackInspectView {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genre: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bitrate_kbps: Option<u32>,
    pub duration_secs: u32,
    pub has_cover_art: bool,
    pub has_synced_lyrics: bool,
    pub has_musicbrainz_match: bool,
    pub is_own_folder: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_name: Option<String>,
    pub is_pending_discovery: bool,
    pub can_relocate: bool,
    pub visible_to_other_users: bool,
    #[serde(default)]
    pub own_playlists: Vec<String>,
}

/// Direct tag field changes requested from the Edit Details tab.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectTagEdits {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default)]
    pub album_artist: Option<String>,
    #[serde(default)]
    pub year: Option<u32>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub track_number: Option<u32>,
    #[serde(default)]
    pub disc_number: Option<u32>,
}

impl DirectTagEdits {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.artist.is_none()
            && self.album.is_none()
            && self.album_artist.is_none()
            && self.year.is_none()
            && self.genre.is_none()
            && self.track_number.is_none()
            && self.disc_number.is_none()
    }
}

/// Explicit release or recording match selected from a rematch dry-run preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetagCandidateChoice {
    pub data_source: String,
    pub id: String,
}

/// Mode for `POST /api/library-care/retag`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TrackRetagMode {
    Direct(DirectTagEdits),
    Rematch {
        #[serde(default)]
        album_mode: bool,
        #[serde(default)]
        candidate: Option<RetagCandidateChoice>,
    },
}

/// Request payload for `POST /api/library-care/retag`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackRetagRequest {
    pub song_id: String,
    #[serde(default)]
    pub album_id: Option<String>,
    pub mode: TrackRetagMode,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub relocate: bool,
}

/// Per-track outcome returned inside [`TrackRetagResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackRetagEntryResult {
    pub song_id: String,
    pub status: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song_id_preserved: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidates: Option<MatchChoices>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Response returned by `POST /api/library-care/retag`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackRetagResponse {
    pub dry_run: bool,
    pub relocated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_status: Option<String>,
    pub entries: Vec<TrackRetagEntryResult>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_care_dtos_roundtrip_serde() {
        let req = BackfillRequest {
            selection: CareTrackSelection::AllMissingFromAudit {
                folder_id: Some("f1".into()),
                limit: 50,
            },
            artwork: true,
            lyrics: true,
            overwrite: false,
        };
        let encoded = serde_json::to_string(&req).unwrap();
        let decoded: BackfillRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, req);

        let retag = TrackRetagRequest {
            song_id: "s1".into(),
            album_id: None,
            mode: TrackRetagMode::Rematch {
                album_mode: true,
                candidate: Some(RetagCandidateChoice {
                    data_source: "MusicBrainz".into(),
                    id: "rel-123".into(),
                }),
            },
            dry_run: true,
            relocate: false,
        };
        let retag_json = serde_json::to_string(&retag).unwrap();
        let retag_dec: TrackRetagRequest = serde_json::from_str(&retag_json).unwrap();
        assert_eq!(retag_dec, retag);
    }

    #[test]
    fn a_status_from_an_older_server_still_reads() {
        let old = r#"{"job_id":"j","state":"running","total":3,"processed":1,
            "artwork_written":1,"lyrics_written":0,"skipped":0,"not_found":0,"errors":0}"#;
        let status: BackfillJobStatus = serde_json::from_str(old).unwrap();
        assert!(!status.replacing && !status.stopping && status.missed.is_empty());
        assert_eq!(status.processed, 1);
    }

    #[test]
    fn backfill_job_state_terminal_flags() {
        assert!(!BackfillJobState::Running.is_terminal());
        assert!(!BackfillJobState::Scanning.is_terminal());
        assert!(BackfillJobState::Completed.is_terminal());
        assert!(BackfillJobState::Cancelled.is_terminal());
        assert!(BackfillJobState::Failed.is_terminal());
    }
}
