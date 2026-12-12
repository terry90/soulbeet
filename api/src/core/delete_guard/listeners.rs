//! Rules 3 and 4 of design section 13: no other listener rated, starred or kept the track in a
//! static playlist, and Navidrome's average shows no rater Soulful cannot read.

use super::{blocked_by_other_user, song_not_found, veto_unknown, Guard};
use crate::auth::UserId;
use crate::core::database_failure;
use crate::models::navidrome_read_failure::NavidromeReadFailureRow;
use crate::models::user::User;
use crate::services::{navidrome_client_for_user, NavidromeLookupError};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserAction, UserActionCode};
use soulbeet::navidrome::models::{keeps_song_averages, NativeSong, SubsonicAlbum, SubsonicSong};
use soulbeet::navidrome::{NativePlaylist, NavidromeClient};
use soulbeet::ImportedItem;
use std::path::Path;
use std::sync::Arc;
use tracing::{info, warn};

/// Sentinel listener `UserId` routed by `LiveListeners` (and test doubles) to the dedicated
/// Navidrome admin service account configured in `app_config`.
pub const SERVICE_ADMIN_LISTENER_ID: &str = "__soulbeet_navidrome_service_admin__";

/// Navidrome user visibility entry used by Rule 4 (`every_rater_read`) to scope
/// unseen-listener checks to users who actually have library access to a song.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavidromeUserAccess {
    pub user_name: String,
    pub is_admin: bool,
    pub library_ids: Vec<i64>,
}

impl NavidromeUserAccess {
    pub fn has_library_access(&self, library_id: i64) -> bool {
        self.is_admin || self.library_ids.contains(&library_id)
    }
}

/// Navidrome as each Soulful user sees it.
#[async_trait::async_trait]
pub trait Listeners: Send + Sync {
    /// `user`'s native record of song `id`; None when they cannot see it.
    async fn native_song(
        &self,
        user: &UserId,
        id: &str,
    ) -> Result<Option<NativeSong>, NavidromeLookupError>;
    /// Batched native lookup for `ids` as `user` sees them. Defaults to looping over
    /// `native_song` for test doubles; `LiveListeners` uses Navidrome's batched `get_native_songs`.
    async fn native_songs(
        &self,
        user: &UserId,
        ids: &[String],
    ) -> Result<Vec<NativeSong>, NavidromeLookupError> {
        let mut out = Vec::new();
        for id in ids {
            if let Some(song) = self.native_song(user, id).await? {
                out.push(song);
            }
        }
        Ok(out)
    }
    /// Recently added native songs visible to `user`. Defaults to empty for test doubles.
    async fn newest_songs(
        &self,
        _user: &UserId,
        _start: u32,
        _end: u32,
    ) -> Result<Vec<NativeSong>, NavidromeLookupError> {
        Ok(Vec::new())
    }
    /// getSong as `user`; None when they cannot see it.
    async fn song(
        &self,
        user: &UserId,
        id: &str,
    ) -> Result<Option<SubsonicSong>, NavidromeLookupError>;
    /// getAlbum as `user`; None when they cannot see it.
    async fn album(
        &self,
        user: &UserId,
        id: &str,
    ) -> Result<Option<SubsonicAlbum>, NavidromeLookupError>;
    async fn set_rating(
        &self,
        user: &UserId,
        id: &str,
        rating: u8,
    ) -> Result<(), NavidromeLookupError>;
    /// The playlists holding song `id` that `user` may see: public ones and their own, every one
    /// for a Navidrome admin.
    async fn song_playlists(
        &self,
        user: &UserId,
        id: &str,
    ) -> Result<Vec<NativePlaylist>, NavidromeLookupError>;
    /// The present songs `user` sees that may be `item` (core::index::candidates); None when
    /// Navidrome cannot be searched for its tags.
    async fn songs_for_item(
        &self,
        user: &UserId,
        item: &ImportedItem,
    ) -> Result<Option<Vec<NativeSong>>, NavidromeLookupError>;
    /// Navidrome's version as `user`'s ping reports it; None when it reports none.
    async fn server_version(&self, user: &UserId) -> Result<Option<String>, NavidromeLookupError>;
    /// The name of every Navidrome user, listed as `user`; None when `user` is not a Navidrome
    /// admin and may not list them.
    async fn navidrome_users(
        &self,
        user: &UserId,
    ) -> Result<Option<Vec<String>>, NavidromeLookupError>;

    /// Full Navidrome users with library access information; defaults to treating
    /// every name from `navidrome_users` as having access to every library.
    async fn navidrome_users_with_libraries(
        &self,
        user: &UserId,
    ) -> Result<Option<Vec<NavidromeUserAccess>>, NavidromeLookupError> {
        Ok(self.navidrome_users(user).await?.map(|names| {
            names
                .into_iter()
                .map(|user_name| NavidromeUserAccess {
                    user_name,
                    is_admin: true,
                    library_ids: Vec::new(),
                })
                .collect()
        }))
    }

    /// Username of the dedicated Navidrome admin service account, when configured.
    /// Defaults to `Ok(None)` for test doubles without a dedicated service admin.
    async fn service_admin_username(&self) -> Result<Option<String>, NavidromeLookupError> {
        Ok(None)
    }
}

/// Each user's client from navidrome_client_for_user, plus the dedicated Navidrome admin
/// service account when `user` is `SERVICE_ADMIN_LISTENER_ID`.
pub struct LiveListeners;

async fn client(user: &UserId) -> Result<Arc<NavidromeClient>, NavidromeLookupError> {
    if user.as_str() == SERVICE_ADMIN_LISTENER_ID {
        return crate::services::navidrome_admin_client()
            .await?
            .map(|(_, c)| c)
            .ok_or(NavidromeLookupError::NotLinked);
    }
    navidrome_client_for_user(&user.to_string()).await
}

#[async_trait::async_trait]
impl Listeners for LiveListeners {
    async fn native_song(
        &self,
        user: &UserId,
        id: &str,
    ) -> Result<Option<NativeSong>, NavidromeLookupError> {
        let navi = client(user).await?;
        navi.get_native_song(id)
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn native_songs(
        &self,
        user: &UserId,
        ids: &[String],
    ) -> Result<Vec<NativeSong>, NavidromeLookupError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let navi = client(user).await?;
        navi.get_native_songs(ids)
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn newest_songs(
        &self,
        user: &UserId,
        start: u32,
        end: u32,
    ) -> Result<Vec<NativeSong>, NavidromeLookupError> {
        let navi = client(user).await?;
        navi.newest_songs(start, end)
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn song(
        &self,
        user: &UserId,
        id: &str,
    ) -> Result<Option<SubsonicSong>, NavidromeLookupError> {
        let navi = client(user).await?;
        navi.get_song(id)
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn album(
        &self,
        user: &UserId,
        id: &str,
    ) -> Result<Option<SubsonicAlbum>, NavidromeLookupError> {
        let navi = client(user).await?;
        navi.get_album(id)
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn set_rating(
        &self,
        user: &UserId,
        id: &str,
        rating: u8,
    ) -> Result<(), NavidromeLookupError> {
        let navi = client(user).await?;
        navi.set_rating(id, rating)
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn song_playlists(
        &self,
        user: &UserId,
        id: &str,
    ) -> Result<Vec<NativePlaylist>, NavidromeLookupError> {
        let navi = client(user).await?;
        navi.get_song_playlists(id)
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn songs_for_item(
        &self,
        user: &UserId,
        item: &ImportedItem,
    ) -> Result<Option<Vec<NativeSong>>, NavidromeLookupError> {
        let navi = client(user).await?;
        crate::core::index::candidates(&navi, item)
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn server_version(&self, user: &UserId) -> Result<Option<String>, NavidromeLookupError> {
        let navi = client(user).await?;
        navi.server_version()
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn navidrome_users(
        &self,
        user: &UserId,
    ) -> Result<Option<Vec<String>>, NavidromeLookupError> {
        let navi = client(user).await?;
        navi.user_names()
            .await
            .map_err(NavidromeLookupError::Client)
    }

    async fn navidrome_users_with_libraries(
        &self,
        user: &UserId,
    ) -> Result<Option<Vec<NavidromeUserAccess>>, NavidromeLookupError> {
        let navi = client(user).await?;
        Ok(navi
            .list_users_full()
            .await
            .map_err(NavidromeLookupError::Client)?
            .map(|users| {
                users
                    .into_iter()
                    .map(|u| NavidromeUserAccess {
                        user_name: u.user_name,
                        is_admin: u.is_admin,
                        library_ids: u.libraries.into_iter().map(|l| l.id).collect(),
                    })
                    .collect()
            }))
    }

    async fn service_admin_username(&self) -> Result<Option<String>, NavidromeLookupError> {
        Ok(crate::services::navidrome_admin_client()
            .await?
            .map(|(username, _)| username))
    }
}

/// What rule 3 read: the ratings rule 4 compares Navidrome's average with, and whose.
pub(crate) struct Read {
    /// The other listeners' ratings of the song above 0.
    ratings: Vec<u8>,
    /// The Soulful names of the linked accounts whose rating of the song this check reads: the
    /// actor's (rule 4 reads it) and each other listener who sees the song.
    names: Vec<String>,
    /// The Soulful names of the other linked accounts that cannot see the song, so their rating
    /// of it is not read.
    unseen: Vec<String>,
    /// Linked listeners whose stale/unreadable sessions were bypassed during a verified
    /// lossy-to-lossless replacement so `every_rater_read` does not re-veto on them.
    bypassed_for_replacement: Vec<String>,
}

/// True when `listed` explicitly shows that `username` does NOT have access to `library_id`.
fn user_lacks_library_access(
    listed: &[NavidromeUserAccess],
    username: &str,
    library_id: i64,
) -> bool {
    if library_id <= 0 {
        return false;
    }
    listed
        .iter()
        .find(|u| u.user_name.eq_ignore_ascii_case(username))
        .is_some_and(|u| !u.has_library_access(library_id))
}

/// Why one other listener keeps the file.
enum Keeps {
    /// Their ratings could not be read, for this reason; admins see it.
    Unreadable(String),
    /// Their reads succeeded and give this refusal.
    Refused(Failure),
}

/// The search Navidrome answers for the tags of `song`.
pub(super) fn item_of(song: &NativeSong) -> ImportedItem {
    ImportedItem {
        path: song.path.clone().into(),
        recording_mbid: song.mbz_recording_id.clone(),
        artist: song.artist.clone(),
        title: song.title.clone(),
        album: song.album.clone(),
        beets_id: None,
        release_mbid: None,
        match_per_mille: None,
    }
}

impl Guard<'_> {
    /// Rule 3 over linked Navidrome users (excluding `actor`).
    /// Readable users are always checked via `marks_of` so private static playlists and
    /// cross-library canonical file visibility checks remain intact even if a user no longer
    /// has access to `song.library_id`. Library access scoping (`user_lacks_library_access`)
    /// is applied lazily only when a listener is unreadable or during `every_rater_read`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) async fn others_permit(
        &self,
        actor: &UserId,
        actor_name: &str,
        song: &NativeSong,
        path: &Path,
    ) -> Result<Read, Failure> {
        self.others_permit_with_options(actor, actor_name, song, path, false)
            .await
    }

    /// Rule 3 with optional verified lossy-to-lossless upgrade tolerance for stale listener sessions.
    pub(crate) async fn others_permit_with_options(
        &self,
        actor: &UserId,
        actor_name: &str,
        song: &NativeSong,
        path: &Path,
        is_lossless_upgrade: bool,
    ) -> Result<Read, Failure> {
        let users = User::linked_to_navidrome_in(self.db)
            .await
            .map_err(|e| database_failure(Stage::Delete, e))?;
        let actor_str = actor.to_string();
        let mut read = Read {
            ratings: Vec::new(),
            names: users
                .iter()
                .filter(|u| u.id == actor_str)
                .map(|u| u.username.clone())
                .collect(),
            unseen: Vec::new(),
            bypassed_for_replacement: Vec::new(),
        };
        let mut refusal = None;
        for user in users.iter().filter(|u| u.id != actor_str) {
            let listener = UserId::new(&user.id);
            let marks = self.marks_of(actor, &listener, actor_name, song, path).await;
            let recorded = match &marks {
                Err(Keeps::Unreadable(error)) => {
                    NavidromeReadFailureRow::record_in(self.db, &user.id, error).await
                }
                _ => NavidromeReadFailureRow::clear_in(self.db, &user.id).await,
            };
            if let Err(e) = recorded {
                warn!(
                    "Could not store whether Navidrome account {} can be read: {e}",
                    user.username
                );
            }
            match marks {
                Ok(None) => {
                    read.unseen.push(user.username.clone());
                }
                Ok(Some(rating)) => {
                    read.names.push(user.username.clone());
                    if rating > 0 {
                        read.ratings.push(rating);
                    }
                }
                Err(Keeps::Unreadable(_)) => {
                    // Lazily verify whether this unreadable account even has access to
                    // `song.library_id` before letting their stale credentials veto.
                    let lacks_access = if song.library_id > 0 {
                        self.navidrome_users
                            .get_or_init(|| self.list_navidrome_users_preferring(Some(actor)))
                            .await
                            .as_ref()
                            .ok()
                            .is_some_and(|listed| {
                                user_lacks_library_access(listed, &user.username, song.library_id)
                            })
                    } else {
                        false
                    };
                    if lacks_access {
                        read.unseen.push(user.username.clone());
                    } else if is_lossless_upgrade {
                        warn!(
                            "Skipping unreadable Navidrome session for {} during verified lossless upgrade of '{}'",
                            user.username, song.title
                        );
                        read.unseen.push(user.username.clone());
                        read.bypassed_for_replacement.push(user.username.clone());
                    } else {
                        refusal.get_or_insert(veto_unknown());
                    }
                }
                Err(Keeps::Refused(f)) => {
                    refusal.get_or_insert(f);
                }
            }
        }

        // After linked Soulbeet users (whose personal library roots were learned above), check
        // the dedicated Navidrome admin service account if configured and distinct from `actor`
        // and all already-checked linked users, so its username enters `read.names` for Rule 4
        // without inserting any fake user_id into `navidrome_read_failures`.
        match self.listeners.service_admin_username().await {
            Ok(Some(admin_name)) => {
                let already_checked = admin_name.eq_ignore_ascii_case(actor_name)
                    || users
                        .iter()
                        .any(|u| u.username.eq_ignore_ascii_case(&admin_name));
                if !already_checked {
                    let svc_id = UserId::new(SERVICE_ADMIN_LISTENER_ID);
                    match self.marks_of(actor, &svc_id, actor_name, song, path).await {
                        Ok(None) => {
                            read.unseen.push(admin_name);
                        }
                        Ok(Some(rating)) => {
                            read.names.push(admin_name);
                            if rating > 0 {
                                read.ratings.push(rating);
                            }
                        }
                        Err(Keeps::Unreadable(err)) => {
                            warn!(
                                "Could not read Navidrome admin service account '{}' during delete check: {err}",
                                admin_name
                            );
                            if is_lossless_upgrade {
                                read.unseen.push(admin_name.clone());
                                read.bypassed_for_replacement.push(admin_name);
                            } else {
                                refusal.get_or_insert(veto_unknown());
                            }
                        }
                        Err(Keeps::Refused(f)) => {
                            refusal.get_or_insert(f);
                        }
                    }
                }
            }
            Ok(None) => {}
            Err(e) => {
                warn!("Could not load Navidrome admin service account during delete check: {e}");
                if !is_lossless_upgrade {
                    refusal.get_or_insert(veto_unknown());
                }
            }
        }

        match refusal {
            Some(f) => Err(f),
            None => Ok(read),
        }
    }

    /// `listener`'s rating of `song` (0 when unrated), None when they cannot see it, or why they
    /// keep it. Their playlists are read whether or not they see the song: Navidrome lists a
    /// playlist's entries by the playlist's visibility, not by the library's
    /// (persistence/playlist_repository.go:238-256), so an entry added before they lost access
    /// still holds the file. The actor's own playlists (named `actor_name`) do not keep it.
    async fn marks_of(
        &self,
        actor: &UserId,
        listener: &UserId,
        actor_name: &str,
        song: &NativeSong,
        path: &Path,
    ) -> Result<Option<u8>, Keeps> {
        let unreadable = |e: NavidromeLookupError| Keeps::Unreadable(e.to_string());
        let blocked = || Keeps::Refused(blocked_by_other_user());
        let mut rating = None;
        if let Some(seen) = self
            .listeners
            .song(listener, &song.id)
            .await
            .map_err(unreadable)?
        {
            let Some(album_id) = seen.album_id.filter(|id| !id.is_empty()) else {
                return Err(Keeps::Unreadable(
                    "Navidrome answers this account without a song's album, as it answers a minimal client"
                        .into(),
                ));
            };
            let seen_rating = seen.user_rating.unwrap_or(0);
            rating = Some(seen_rating);
            if seen_rating > 1 || seen.starred.is_some() {
                return Err(blocked());
            }
            let Some(album) = self
                .listeners
                .album(listener, &album_id)
                .await
                .map_err(unreadable)?
            else {
                return Err(Keeps::Unreadable(
                    "Navidrome does not show this account the album of a song it shows".into(),
                ));
            };
            let Some(album_rating) = album.user_rating else {
                return Err(Keeps::Unreadable(
                    "Navidrome answers this account without an album's rating, as it answers a legacy client"
                        .into(),
                ));
            };
            if album_rating > 1 || album.starred.is_some() {
                return Err(blocked());
            }
        }
        let playlists = self
            .listeners
            .song_playlists(listener, &song.id)
            .await
            .map_err(unreadable)?;
        if kept_in_playlist(&playlists, actor_name) {
            return Err(blocked());
        }
        // The same file may be another song this listener sees (another library, a link), or
        // one whose file Soulful cannot find.
        let Some(candidates) = self
            .listeners
            .songs_for_item(listener, &item_of(song))
            .await
            .map_err(unreadable)?
        else {
            return Err(Keeps::Refused(veto_unknown()));
        };
        if self
            .another_record_for(actor, Some(listener), song, path, &candidates)
            .await
            .map_err(Keeps::Refused)?
            != super::paths::Other::Different
        {
            return Err(Keeps::Refused(veto_unknown()));
        }
        Ok(rating)
    }

    /// Rule 3 in the actor's own read (D3), which also shows the public playlists of Navidrome
    /// users without a Soulful account: blocked_by_other_user when a static playlist holding
    /// `song_id` is not the actor's (`actor_name`, kept_in_playlist); else the actor's own
    /// playlists holding it, smart ones included, as Navidrome lists them, for the preview to
    /// show. A read error is the actor's own failure, with its error as the message.
    pub(crate) async fn own_playlists(
        &self,
        actor: &UserId,
        actor_name: &str,
        song_id: &str,
    ) -> Result<Vec<NativePlaylist>, Failure> {
        let playlists = self
            .listeners
            .song_playlists(actor, song_id)
            .await
            .map_err(|e| e.failure(Stage::Delete, e.to_string()))?;
        if kept_in_playlist(&playlists, actor_name) {
            return Err(blocked_by_other_user());
        }
        Ok(playlists
            .into_iter()
            .filter(|p| owned_by(p, actor_name))
            .collect())
    }

    /// Rule 4: reads `actor`'s record of `song` again (N1), re-sends N1's rating so Navidrome
    /// recomputes the average, reads it again (N2), and compares N2's average with the mean of
    /// N1's rating (when above 0) and the other listeners' ratings in `others`: a difference
    /// beyond Navidrome's rounding is blocked_by_other_user. Navidrome before 0.60.0 or an
    /// unknown version keeps no average to compare, so every file is veto_unknown; a version
    /// the actor's own Navidrome does not answer is that read's own failure, with its error as
    /// the cause. An absent average means nobody rated the song (`omitempty`), which cannot be
    /// so while the actor rated it: that is veto_unknown too. When the ratings read are all 1
    /// (or none), an average that equals their mean has no other rating above 1 in it. When one
    /// is above 1, a Navidrome user Soulful cannot read who gave ratings that keep the mean
    /// hides in it, so the file passes only when no such user exists (every_rater_read). N2
    /// comes back for the caller to act on.
    pub(crate) async fn no_unknown_rater(
        &self,
        actor: &UserId,
        song: &NativeSong,
        others: &Read,
    ) -> Result<NativeSong, Failure> {
        let own = |e: NavidromeLookupError| e.failure(Stage::Delete, e.to_string());
        let version = self.listeners.server_version(actor).await.map_err(|e| {
            e.failure(
                Stage::Delete,
                "Soulbeet could not read your Navidrome server's version, which this deletion check needs",
            )
        })?;
        if !version.as_deref().is_some_and(keeps_song_averages) {
            return Err(navidrome_too_old(version.as_deref()));
        }
        let before = self
            .listeners
            .native_song(actor, &song.id)
            .await
            .map_err(own)?
            .ok_or_else(song_not_found)?;
        self.listeners
            .set_rating(actor, &song.id, before.rating)
            .await
            .map_err(own)?;
        let after = self
            .listeners
            .native_song(actor, &song.id)
            .await
            .map_err(own)?
            .ok_or_else(song_not_found)?;
        let average = match after.average_rating {
            Some(average) => average,
            None if before.rating > 0 => return Err(veto_unknown()),
            None => 0.0,
        };
        let raters: Vec<u8> = std::iter::once(before.rating)
            .chain(others.ratings.iter().copied())
            .collect();
        if !average_matches(average, positive_mean(&raters)) {
            return Err(blocked_by_other_user());
        }
        if raters.iter().any(|r| *r > 1) {
            self.every_rater_read_with_prefer(&after, others, Some(actor))
                .await?;
        }
        Ok(after)
    }

    /// Whether every Navidrome user who has access to `song.library_id` is a linked account whose
    /// rating this check read (`read`). Scoping by `song.library_id` allows per-user private
    /// Navidrome libraries to delete or upgrade tracks rated > 1 without being falsely vetoed by
    /// other users who cannot access that library.
    #[cfg_attr(not(test), allow(dead_code))]
    async fn every_rater_read(&self, song: &NativeSong, read: &Read) -> Result<(), Failure> {
        self.every_rater_read_with_prefer(song, read, None).await
    }

    async fn every_rater_read_with_prefer(
        &self,
        song: &NativeSong,
        read: &Read,
        prefer: Option<&UserId>,
    ) -> Result<(), Failure> {
        let listed = self
            .navidrome_users
            .get_or_init(|| self.list_navidrome_users_preferring(prefer))
            .await
            .clone()?;
        let among =
            |names: &[String], name: &str| names.iter().any(|n| n.eq_ignore_ascii_case(name));
        let unread: Vec<&str> = listed
            .iter()
            .filter(|u| song.library_id <= 0 || u.has_library_access(song.library_id))
            .filter(|u| {
                !among(&read.names, &u.user_name)
                    && !among(&read.bypassed_for_replacement, &u.user_name)
            })
            .map(|u| u.user_name.as_str())
            .collect();
        if unread.is_empty() {
            return Ok(());
        }
        info!(
            "Navidrome users whose ratings Soulbeet did not read keep a file: {}",
            unread.join(", ")
        );
        Err(unknown_listener(
            if unread.iter().any(|name| among(&read.unseen, name)) {
                UnknownListener::CannotSee
            } else {
                UnknownListener::NotSignedIn
            },
        ))
    }

    /// Navidrome's users (with library access), trying the dedicated Navidrome admin service
    /// account first when configured, then the first linked account that may list them (trying
    /// `prefer` first when provided). None of them may (none is a Navidrome admin):
    /// unknown_listener NoAdmin; a read that failed before any list was read:
    /// unknown_listener Unreadable with its error.
    pub(super) async fn list_navidrome_users_preferring(
        &self,
        prefer: Option<&UserId>,
    ) -> Result<Vec<NavidromeUserAccess>, Failure> {
        let mut failed = None;
        match self.listeners.service_admin_username().await {
            Ok(Some(admin_name)) => {
                match self
                    .listeners
                    .navidrome_users_with_libraries(&UserId::new(SERVICE_ADMIN_LISTENER_ID))
                    .await
                {
                    Ok(Some(listed)) => return Ok(listed),
                    Ok(None) => {
                        warn!(
                            "Navidrome admin service account '{admin_name}' is not permitted to list Navidrome users"
                        );
                    }
                    Err(e) => {
                        warn!(
                            "Could not list Navidrome's users as service admin '{admin_name}': {e}"
                        );
                        failed.get_or_insert(e);
                    }
                }
            }
            Ok(None) => {}
            Err(e) => {
                warn!("Could not load Navidrome admin service account to list users: {e}");
                failed.get_or_insert(e);
            }
        }
        let mut users = User::linked_to_navidrome_in(self.db)
            .await
            .map_err(|e| database_failure(Stage::Delete, e))?;
        if let Some(pref) = prefer {
            let pref_str = pref.to_string();
            if let Some(pos) = users.iter().position(|u| u.id == pref_str) {
                let first = users.remove(pos);
                users.insert(0, first);
            }
        }
        for user in &users {
            match self
                .listeners
                .navidrome_users_with_libraries(&UserId::new(&user.id))
                .await
            {
                Ok(Some(listed)) => return Ok(listed),
                Ok(None) => {}
                Err(e) => {
                    warn!("Could not list Navidrome's users as {}: {e}", user.username);
                    failed.get_or_insert(e);
                }
            }
        }
        Err(unknown_listener(match failed {
            Some(e) => UnknownListener::Unreadable(e),
            None => UnknownListener::NoAdmin,
        }))
    }
}

/// Whether one of `playlists` keeps their song for a listener other than `actor_name`: a static
/// playlist (a smart one's rules picked the song, not a person) whose owner is not the actor,
/// names compared without regard to ASCII case as Navidrome's login compares them
/// (persistence/user_repository.go:203).
fn kept_in_playlist(playlists: &[NativePlaylist], actor_name: &str) -> bool {
    playlists
        .iter()
        .any(|p| !p.is_smart() && !owned_by(p, actor_name))
}

/// D3's ownership: `playlist`'s owner is the user named `name`, compared without regard to ASCII
/// case as Navidrome's login compares them (persistence/user_repository.go:203), which also
/// refuses two names that differ only so (:342).
fn owned_by(playlist: &NativePlaylist, name: &str) -> bool {
    playlist.owner_name.eq_ignore_ascii_case(name)
}

/// Why Soulful cannot show that no Navidrome user it cannot read rated a track.
enum UnknownListener {
    /// No linked account is a Navidrome admin, so Navidrome's users cannot be listed.
    NoAdmin,
    /// Listing them failed with this error.
    Unreadable(NavidromeLookupError),
    /// Navidrome lists a user who has no linked Soulful account.
    NotSignedIn,
    /// A linked account Navidrome lists cannot see the song (per-user libraries), so a rating
    /// it gave the song earlier stays in the average unread.
    CannotSee,
}

/// Rule 4 cannot rule out a rater Soulful cannot read; the next step says how it can.
fn unknown_listener(why: UnknownListener) -> Failure {
    let failure = |retry| {
        Failure::new(
            FailureCode::DeleteVetoUnknown,
            Stage::Delete,
            retry,
            "Another Navidrome listener Soulbeet cannot read may have rated this track",
        )
    };
    match why {
        UnknownListener::NoAdmin => failure(RetryAdvice::NeedsUser)
            .with_user_action(UserAction::new(
            UserActionCode::RelinkNavidrome,
            "Sign in to Soulbeet once as a Navidrome admin, so Soulbeet can list Navidrome's users",
            "Soulbeet sign-in",
        )),
        UnknownListener::NotSignedIn => failure(RetryAdvice::NeedsUser)
            .with_user_action(UserAction::new(
            UserActionCode::RelinkNavidrome,
            "Have every Navidrome user sign in to Soulbeet once, so Soulbeet can read their ratings",
            "Soulbeet sign-in",
        )),
        UnknownListener::CannotSee => Failure::new(
            FailureCode::DeleteVetoUnknown,
            Stage::Delete,
            RetryAdvice::NeedsUser,
            "A linked listener's Navidrome account cannot see this track, so Soulbeet cannot rule out a rating they gave it earlier, and the copy is kept",
        )
        .with_user_action(UserAction::new(
            UserActionCode::ConfigureNavidrome,
            "Give every Navidrome account linked to Soulbeet access to this track's library, so Soulbeet can read their ratings of it",
            "Navidrome's user settings",
        )),
        // The lookup error's own cause (Navidrome's answer), none for a stored password.
        UnknownListener::Unreadable(e) => Failure {
            cause: e.failure(Stage::Delete, String::new()).cause,
            ..failure(RetryAdvice::SameSourceLater)
        },
    }
}

/// Navidrome cannot show other listeners' ratings: it reports `version`.
fn navidrome_too_old(version: Option<&str>) -> Failure {
    Failure::new(
        FailureCode::DeleteVetoUnknown,
        Stage::Delete,
        RetryAdvice::SameSourceLater,
        format!(
            "Navidrome 0.60 or newer is needed to see other listeners' ratings (this server reports {})",
            version.unwrap_or("no version")
        ),
    )
}

/// The mean of the ratings above 0, 0 for none, unrounded.
fn positive_mean(ratings: &[u8]) -> f64 {
    let positive: Vec<f64> = ratings
        .iter()
        .filter(|r| **r > 0)
        .map(|r| f64::from(*r))
        .collect();
    if positive.is_empty() {
        return 0.0;
    }
    positive.iter().sum::<f64>() / positive.len() as f64
}

/// Whether Navidrome's `average`, which it rounds to 2 decimals in SQLite (`round(avg(rating),
/// 2)`, persistence/sql_annotations.go:150-158), is `mean`: they differ by no more than that
/// rounding.
fn average_matches(average: f64, mean: f64) -> bool {
    (average - mean).abs() <= 0.005 + 1e-9
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_average_matches_a_mean_navidrome_rounded_either_way() {
        assert_eq!(positive_mean(&[]), 0.0);
        assert_eq!(positive_mean(&[0]), 0.0);
        assert_eq!(positive_mean(&[1, 0, 2, 2]), 5.0 / 3.0);
        // 9/8 = 1.125: SQLite may round the half-cent either way.
        let mean = positive_mean(&[2, 1, 1, 1, 1, 1, 1, 1]);
        assert_eq!(mean, 1.125);
        assert!(average_matches(1.12, mean));
        assert!(average_matches(1.13, mean));
        assert!(!average_matches(1.14, mean));
        assert!(average_matches(1.67, positive_mean(&[1, 2, 2])));
    }

    #[tokio::test]
    async fn every_rater_read_ignores_users_without_access_to_private_library() {
        use crate::core::delete_guard::test_support::Library;

        let lib = Library::new().await;
        // Alice has a song in private library 2; bob is a Navidrome user who only has access
        // to library 3, while carol is a Navidrome admin (or has access to library 2).
        struct PrivateLibListeners {
            users: Vec<NavidromeUserAccess>,
        }

        #[async_trait::async_trait]
        impl Listeners for PrivateLibListeners {
            async fn native_song(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<NativeSong>, NavidromeLookupError> {
                Ok(None)
            }
            async fn song(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<SubsonicSong>, NavidromeLookupError> {
                Ok(None)
            }
            async fn album(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<SubsonicAlbum>, NavidromeLookupError> {
                Ok(None)
            }
            async fn set_rating(
                &self,
                _user: &UserId,
                _id: &str,
                _rating: u8,
            ) -> Result<(), NavidromeLookupError> {
                Ok(())
            }
            async fn song_playlists(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Vec<NativePlaylist>, NavidromeLookupError> {
                Ok(vec![])
            }
            async fn songs_for_item(
                &self,
                _user: &UserId,
                _item: &ImportedItem,
            ) -> Result<Option<Vec<NativeSong>>, NavidromeLookupError> {
                Ok(Some(vec![]))
            }
            async fn server_version(
                &self,
                _user: &UserId,
            ) -> Result<Option<String>, NavidromeLookupError> {
                Ok(Some("0.60.0".into()))
            }
            async fn navidrome_users(
                &self,
                _user: &UserId,
            ) -> Result<Option<Vec<String>>, NavidromeLookupError> {
                Ok(Some(self.users.iter().map(|u| u.user_name.clone()).collect()))
            }
            async fn navidrome_users_with_libraries(
                &self,
                _user: &UserId,
            ) -> Result<Option<Vec<NavidromeUserAccess>>, NavidromeLookupError> {
                Ok(Some(self.users.clone()))
            }
        }

        let mut song = lib.record("s1");
        song.library_id = 2;
        song.rating = 5;

        // Case 1: bob has access only to library 3 -> bob cannot rate song in library 2,
        // so every_rater_read MUST allow deleting/upgrading alice's >1-star song.
        let listeners_isolated = PrivateLibListeners {
            users: vec![
                NavidromeUserAccess {
                    user_name: "alice".into(),
                    is_admin: false,
                    library_ids: vec![2],
                },
                NavidromeUserAccess {
                    user_name: "bob".into(),
                    is_admin: false,
                    library_ids: vec![3],
                },
            ],
        };
        let guard_isolated = Guard::new(&lib.db, &listeners_isolated, None);
        let read = Read {
            ratings: vec![],
            names: vec!["alice".into()],
            unseen: vec!["bob".into()],
            bypassed_for_replacement: vec![],
        };
        assert_eq!(guard_isolated.every_rater_read(&song, &read).await, Ok(()));

        // Case 2: unlinked user dave DOES have access to library 2 -> MUST veto.
        let listeners_shared = PrivateLibListeners {
            users: vec![
                NavidromeUserAccess {
                    user_name: "alice".into(),
                    is_admin: false,
                    library_ids: vec![2],
                },
                NavidromeUserAccess {
                    user_name: "dave".into(),
                    is_admin: false,
                    library_ids: vec![2],
                },
            ],
        };
        let guard_shared = Guard::new(&lib.db, &listeners_shared, None);
        let err = guard_shared.every_rater_read(&song, &read).await.unwrap_err();
        assert_eq!(err.code, FailureCode::DeleteVetoUnknown);
    }

    #[tokio::test]
    async fn others_permit_scopes_to_song_library_and_allows_lossy_replacement_past_stale_session() {
        use crate::core::delete_guard::test_support::Library;

        struct ScopedStaleListeners {
            users: Vec<NavidromeUserAccess>,
            bob_calls: std::sync::atomic::AtomicUsize,
        }

        #[async_trait::async_trait]
        impl Listeners for ScopedStaleListeners {
            async fn native_song(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<NativeSong>, NavidromeLookupError> {
                Ok(None)
            }
            async fn song(
                &self,
                user: &UserId,
                _id: &str,
            ) -> Result<Option<SubsonicSong>, NavidromeLookupError> {
                if user.to_string() == "bob" {
                    self.bob_calls
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return Err(NavidromeLookupError::Client(
                        soulbeet::NavidromeError::Subsonic {
                            code: 40,
                            message: "Wrong username or password".into(),
                        },
                    ));
                }
                Ok(None)
            }
            async fn album(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<SubsonicAlbum>, NavidromeLookupError> {
                Ok(None)
            }
            async fn set_rating(
                &self,
                _user: &UserId,
                _id: &str,
                _rating: u8,
            ) -> Result<(), NavidromeLookupError> {
                Ok(())
            }
            async fn song_playlists(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Vec<NativePlaylist>, NavidromeLookupError> {
                Ok(vec![])
            }
            async fn songs_for_item(
                &self,
                _user: &UserId,
                _item: &ImportedItem,
            ) -> Result<Option<Vec<NativeSong>>, NavidromeLookupError> {
                Ok(Some(vec![]))
            }
            async fn server_version(
                &self,
                _user: &UserId,
            ) -> Result<Option<String>, NavidromeLookupError> {
                Ok(Some("0.60.0".into()))
            }
            async fn navidrome_users(
                &self,
                user: &UserId,
            ) -> Result<Option<Vec<String>>, NavidromeLookupError> {
                if user.to_string() == "alice" {
                    Ok(Some(self.users.iter().map(|u| u.user_name.clone()).collect()))
                } else {
                    Ok(None)
                }
            }
            async fn navidrome_users_with_libraries(
                &self,
                user: &UserId,
            ) -> Result<Option<Vec<NavidromeUserAccess>>, NavidromeLookupError> {
                if user.to_string() == "alice" {
                    Ok(Some(self.users.clone()))
                } else {
                    Ok(None)
                }
            }
        }

        let lib = Library::new().await;
        let path = std::fs::canonicalize(lib.root.join("music/alice/A/x.flac")).unwrap();

        // Case 1: Alice's song is in private library 2; Bob only has access to library 3 and
        // has a stale/changed Navidrome password. Bob is queried first, hits Unreadable, is
        // lazily scoped out because Bob lacks library 2 access, and MUST NOT block Alice.
        let mut private_song = lib.record("s1");
        private_song.library_id = 2;
        let isolated = ScopedStaleListeners {
            users: vec![
                NavidromeUserAccess {
                    user_name: "alice".into(),
                    is_admin: true,
                    library_ids: vec![2],
                },
                NavidromeUserAccess {
                    user_name: "bob".into(),
                    is_admin: false,
                    library_ids: vec![3],
                },
            ],
            bob_calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let guard_iso = Guard::new(&lib.db, &isolated, None);
        let read = guard_iso
            .others_permit(&lib.alice(), "alice", &private_song, &path)
            .await
            .expect("unreadable bob without library 2 access must not block alice");
        assert_eq!(
            isolated.bob_calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "bob is queried once and lazily ignored on Unreadable when lacking library 2 access"
        );
        assert_eq!(read.unseen, vec!["bob".to_string()]);

        // Case 2: Default library 1 where Bob only has library 2 and a stale password ->
        // lazily checks library access and skips Bob without vetoing.
        let mut default_lib_song = lib.record("s1");
        default_lib_song.library_id = 1;
        let lazy_isolated = ScopedStaleListeners {
            users: vec![
                NavidromeUserAccess {
                    user_name: "alice".into(),
                    is_admin: true,
                    library_ids: vec![1],
                },
                NavidromeUserAccess {
                    user_name: "bob".into(),
                    is_admin: false,
                    library_ids: vec![2],
                },
            ],
            bob_calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let guard_lazy = Guard::new(&lib.db, &lazy_isolated, None);
        let read = guard_lazy
            .others_permit(&lib.alice(), "alice", &default_lib_song, &path)
            .await
            .expect("bob without library 1 access must be lazily ignored on stale session");
        assert_eq!(read.unseen, vec!["bob".to_string()]);

        // Case 3: Bob DOES have access to library 2 and has a stale password:
        // - normal deletion vetoes with DeleteVetoUnknown;
        // - verified lossy replacement (`is_lossy_replacement = true`) does not let Bob's stale
        //   session freeze the FLAC upgrade.
        let shared = ScopedStaleListeners {
            users: vec![
                NavidromeUserAccess {
                    user_name: "alice".into(),
                    is_admin: true,
                    library_ids: vec![2],
                },
                NavidromeUserAccess {
                    user_name: "bob".into(),
                    is_admin: false,
                    library_ids: vec![2],
                },
            ],
            bob_calls: std::sync::atomic::AtomicUsize::new(0),
        };
        let guard_shared = Guard::new(&lib.db, &shared, None);
        let err = guard_shared
            .others_permit(&lib.alice(), "alice", &private_song, &path)
            .await
            .err()
            .expect("normal delete must still veto when shared listener is unreadable");
        assert_eq!(err.code, FailureCode::DeleteVetoUnknown);

        let lossy_read = guard_shared
            .others_permit_with_options(&lib.alice(), "alice", &private_song, &path, true)
            .await
            .expect("verified lossy replacement must not be frozen by a stale listener session");
        assert_eq!(lossy_read.bypassed_for_replacement, vec!["bob".to_string()]);
        assert_eq!(
            guard_shared
                .every_rater_read(&private_song, &lossy_read)
                .await,
            Ok(())
        );
    }

    #[tokio::test]
    async fn readable_user_without_library_access_still_vetoes_via_playlist() {
        use crate::core::delete_guard::test_support::Library;

        struct PlaylistVetoListeners {
            users: Vec<NavidromeUserAccess>,
            bob_playlists: Vec<NativePlaylist>,
        }

        #[async_trait::async_trait]
        impl Listeners for PlaylistVetoListeners {
            async fn native_song(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<NativeSong>, NavidromeLookupError> {
                Ok(None)
            }
            async fn song(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<SubsonicSong>, NavidromeLookupError> {
                // Bob cannot see the song directly because Bob lost library 2 access.
                Ok(None)
            }
            async fn album(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<SubsonicAlbum>, NavidromeLookupError> {
                Ok(None)
            }
            async fn set_rating(
                &self,
                _user: &UserId,
                _id: &str,
                _rating: u8,
            ) -> Result<(), NavidromeLookupError> {
                Ok(())
            }
            async fn song_playlists(
                &self,
                user: &UserId,
                _id: &str,
            ) -> Result<Vec<NativePlaylist>, NavidromeLookupError> {
                if user.to_string() == "bob" {
                    Ok(self.bob_playlists.clone())
                } else {
                    Ok(vec![])
                }
            }
            async fn songs_for_item(
                &self,
                _user: &UserId,
                _item: &ImportedItem,
            ) -> Result<Option<Vec<NativeSong>>, NavidromeLookupError> {
                Ok(Some(vec![]))
            }
            async fn server_version(
                &self,
                _user: &UserId,
            ) -> Result<Option<String>, NavidromeLookupError> {
                Ok(Some("0.60.0".into()))
            }
            async fn navidrome_users(
                &self,
                user: &UserId,
            ) -> Result<Option<Vec<String>>, NavidromeLookupError> {
                if user.to_string() == "alice" {
                    Ok(Some(self.users.iter().map(|u| u.user_name.clone()).collect()))
                } else {
                    Ok(None)
                }
            }
            async fn navidrome_users_with_libraries(
                &self,
                user: &UserId,
            ) -> Result<Option<Vec<NavidromeUserAccess>>, NavidromeLookupError> {
                if user.to_string() == "alice" {
                    Ok(Some(self.users.clone()))
                } else {
                    Ok(None)
                }
            }
        }

        let lib = Library::new().await;
        let path = std::fs::canonicalize(lib.root.join("music/alice/A/x.flac")).unwrap();
        let mut private_song = lib.record("s1");
        private_song.library_id = 2;

        // Bob is readable, lacks access to library 2 (only library 3), but still keeps the song
        // in Bob's private static playlist (added before losing library access).
        let listeners = PlaylistVetoListeners {
            users: vec![
                NavidromeUserAccess {
                    user_name: "alice".into(),
                    is_admin: true,
                    library_ids: vec![2],
                },
                NavidromeUserAccess {
                    user_name: "bob".into(),
                    is_admin: false,
                    library_ids: vec![3],
                },
            ],
            bob_playlists: vec![NativePlaylist {
                id: "pl-bob-private".into(),
                name: "Bob's Classics".into(),
                owner_name: "bob".into(),
                sync: false,
                song_count: 1,
                rules: None,
            }],
        };
        let guard = Guard::new(&lib.db, &listeners, None);
        let err = guard
            .others_permit(&lib.alice(), "alice", &private_song, &path)
            .await
            .err()
            .expect("readable user without library access who holds song in playlist must veto");
        assert_eq!(err.code, FailureCode::DeleteBlockedByOtherUser);
    }

    #[tokio::test]
    async fn service_admin_satisfies_rule_4_without_recording_read_failures() {
        use crate::core::delete_guard::test_support::Library;

        struct ServiceAdminListeners {
            users: Vec<NavidromeUserAccess>,
            svc_rating: u8,
            svc_unreadable: bool,
        }

        #[async_trait::async_trait]
        impl Listeners for ServiceAdminListeners {
            async fn native_song(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<NativeSong>, NavidromeLookupError> {
                Ok(None)
            }
            async fn song(
                &self,
                user: &UserId,
                id: &str,
            ) -> Result<Option<SubsonicSong>, NavidromeLookupError> {
                if user.as_str() == SERVICE_ADMIN_LISTENER_ID {
                    if self.svc_unreadable {
                        return Err(NavidromeLookupError::PasswordUnreadable);
                    }
                    return Ok(Some(
                        serde_json::from_value(serde_json::json!({
                            "id": id,
                            "title": "Track",
                            "artist": "Artist",
                            "album": "Album",
                            "albumId": "alb-1",
                            "userRating": self.svc_rating,
                        }))
                        .unwrap(),
                    ));
                }
                Ok(None)
            }
            async fn album(
                &self,
                _user: &UserId,
                id: &str,
            ) -> Result<Option<SubsonicAlbum>, NavidromeLookupError> {
                Ok(Some(
                    serde_json::from_value(serde_json::json!({
                        "id": id,
                        "name": "Album",
                        "title": "Album",
                        "userRating": 0,
                    }))
                    .unwrap(),
                ))
            }
            async fn set_rating(
                &self,
                _user: &UserId,
                _id: &str,
                _rating: u8,
            ) -> Result<(), NavidromeLookupError> {
                Ok(())
            }
            async fn song_playlists(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Vec<NativePlaylist>, NavidromeLookupError> {
                Ok(vec![])
            }
            async fn songs_for_item(
                &self,
                _user: &UserId,
                _item: &ImportedItem,
            ) -> Result<Option<Vec<NativeSong>>, NavidromeLookupError> {
                Ok(Some(vec![]))
            }
            async fn server_version(
                &self,
                _user: &UserId,
            ) -> Result<Option<String>, NavidromeLookupError> {
                Ok(Some("0.60.3".into()))
            }
            async fn navidrome_users(
                &self,
                user: &UserId,
            ) -> Result<Option<Vec<String>>, NavidromeLookupError> {
                if user.as_str() == SERVICE_ADMIN_LISTENER_ID {
                    Ok(Some(self.users.iter().map(|u| u.user_name.clone()).collect()))
                } else {
                    Ok(None)
                }
            }
            async fn navidrome_users_with_libraries(
                &self,
                user: &UserId,
            ) -> Result<Option<Vec<NavidromeUserAccess>>, NavidromeLookupError> {
                if user.as_str() == SERVICE_ADMIN_LISTENER_ID {
                    Ok(Some(self.users.clone()))
                } else {
                    Ok(None)
                }
            }
            async fn service_admin_username(&self) -> Result<Option<String>, NavidromeLookupError> {
                Ok(Some("nd-admin".into()))
            }
        }

        let lib = Library::new().await;
        let path = std::fs::canonicalize(lib.root.join("music/alice/A/x.flac")).unwrap();
        let mut song = lib.record("s1");
        song.library_id = 2;
        song.rating = 5;

        // Household users alice & bob are BOTH non-admins; only `nd-admin` is a Navidrome admin.
        let users = vec![
            NavidromeUserAccess {
                user_name: "nd-admin".into(),
                is_admin: true,
                library_ids: vec![],
            },
            NavidromeUserAccess {
                user_name: "alice".into(),
                is_admin: false,
                library_ids: vec![2],
            },
            NavidromeUserAccess {
                user_name: "bob".into(),
                is_admin: false,
                library_ids: vec![3],
            },
        ];

        // 1. Service admin has rating 0: enters `read.names`, Rule 4 lists users via service admin
        //    and passes without NotSignedIn or NoAdmin!
        let ok_listeners = ServiceAdminListeners {
            users: users.clone(),
            svc_rating: 0,
            svc_unreadable: false,
        };
        let guard = Guard::new(&lib.db, &ok_listeners, None);
        let read = guard
            .others_permit(&lib.alice(), "alice", &song, &path)
            .await
            .expect("service admin with 0 rating should permit deletion");
        assert!(read.names.iter().any(|n| n == "nd-admin"));
        assert_eq!(guard.every_rater_read(&song, &read).await, Ok(()));
        assert!(
            NavidromeReadFailureRow::all_in(&lib.db)
                .await
                .unwrap()
                .is_empty(),
            "service admin must never write into navidrome_read_failures"
        );

        // 2. Service admin rated the song 4 stars: must still veto as DeleteBlockedByOtherUser!
        let rated_listeners = ServiceAdminListeners {
            users: users.clone(),
            svc_rating: 4,
            svc_unreadable: false,
        };
        let guard_rated = Guard::new(&lib.db, &rated_listeners, None);
        let err = guard_rated
            .others_permit(&lib.alice(), "alice", &song, &path)
            .await
            .err()
            .expect("service admin rating >= 2 must block deletion");
        assert_eq!(err.code, FailureCode::DeleteBlockedByOtherUser);

        // 3. Unreadable service admin vetoes safely AND still never writes a fake user_id into
        //    `navidrome_read_failures`!
        let bad_listeners = ServiceAdminListeners {
            users,
            svc_rating: 0,
            svc_unreadable: true,
        };
        let guard_bad = Guard::new(&lib.db, &bad_listeners, None);
        let err = guard_bad
            .others_permit(&lib.alice(), "alice", &song, &path)
            .await
            .err()
            .expect("unreadable service admin must veto");
        assert_eq!(err.code, FailureCode::DeleteVetoUnknown);
        assert!(
            NavidromeReadFailureRow::all_in(&lib.db)
                .await
                .unwrap()
                .is_empty(),
            "unreadable service admin must never insert a fake user_id into navidrome_read_failures"
        );
    }

    #[tokio::test]
    async fn service_admin_lookup_error_fails_closed_for_normal_delete() {
        use crate::core::delete_guard::test_support::Library;

        struct BrokenServiceAdminListeners;

        #[async_trait::async_trait]
        impl Listeners for BrokenServiceAdminListeners {
            async fn native_song(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<NativeSong>, NavidromeLookupError> {
                Ok(None)
            }
            async fn song(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<SubsonicSong>, NavidromeLookupError> {
                Ok(None)
            }
            async fn album(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Option<SubsonicAlbum>, NavidromeLookupError> {
                Ok(None)
            }
            async fn set_rating(
                &self,
                _user: &UserId,
                _id: &str,
                _rating: u8,
            ) -> Result<(), NavidromeLookupError> {
                Ok(())
            }
            async fn song_playlists(
                &self,
                _user: &UserId,
                _id: &str,
            ) -> Result<Vec<NativePlaylist>, NavidromeLookupError> {
                Ok(vec![])
            }
            async fn songs_for_item(
                &self,
                _user: &UserId,
                _item: &ImportedItem,
            ) -> Result<Option<Vec<NativeSong>>, NavidromeLookupError> {
                Ok(Some(vec![]))
            }
            async fn server_version(
                &self,
                _user: &UserId,
            ) -> Result<Option<String>, NavidromeLookupError> {
                Ok(Some("0.60.3".into()))
            }
            async fn navidrome_users(
                &self,
                _user: &UserId,
            ) -> Result<Option<Vec<String>>, NavidromeLookupError> {
                Ok(None)
            }
            async fn service_admin_username(&self) -> Result<Option<String>, NavidromeLookupError> {
                Err(NavidromeLookupError::PasswordUnreadable)
            }
        }

        let lib = Library::new().await;
        let path = std::fs::canonicalize(lib.root.join("music/alice/A/x.flac")).unwrap();
        let mut song = lib.record("s1");
        song.rating = 1; // actor rated 1 star (normal deletion)

        let guard = Guard::new(&lib.db, &BrokenServiceAdminListeners, None);
        let err = guard
            .others_permit(&lib.alice(), "alice", &song, &path)
            .await
            .err()
            .expect("service_admin_username() error must fail closed for normal deletion");
        assert_eq!(err.code, FailureCode::DeleteVetoUnknown);

        // Also check rating = 0 (unrated normal deletion)
        song.rating = 0;
        let err0 = guard
            .others_permit(&lib.alice(), "alice", &song, &path)
            .await
            .err()
            .expect("service_admin_username() error must fail closed for unrated normal deletion");
        assert_eq!(err0.code, FailureCode::DeleteVetoUnknown);

        // Verified lossless upgrade should not fail closed on this lookup error alone
        let upgrade_res = guard
            .others_permit_with_options(&lib.alice(), "alice", &song, &path, true)
            .await;
        assert!(
            upgrade_res.is_ok(),
            "lossless upgrade should bypass unreadable service_admin_username: {:?}",
            upgrade_res.err()
        );
    }
}
