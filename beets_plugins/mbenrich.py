"""MusicBrainz genre and singleton cover art enrichment for beets.

Fills two gaps in upstream beets:

1. Genres: beets 2.11's bundled lastgenre plugin uses a hardcoded Last.fm API
   key that Last.fm now rejects with HTTP 403 (Pro Required), returning no
   genres silently. Meanwhile, beets' built-in musicbrainz plugin only reads
   genres on full album lookups (not singletons) and does not fall back to
   artist genres when a release has none. This plugin fetches MusicBrainz
   community genres (recording, release, release-group, and artist fallback)
   whenever an imported album or singleton has no genres yet.

2. Singleton cover art: beets' fetchart plugin explicitly skips singletons
   (`if task.is_album:`) and embedart only listens to Album.set_art(). When
   single-track downloads run under `beet import -s`, tracks from sources
   without embedded artwork land in the library with no cover art. This plugin
   downloads front cover art from the Cover Art Archive during the import
   stage and embeds it after `manipulate_files` has copied/moved the file into
   the library (so source files in the download folder are never modified).

All network lookups are best-effort and rate-limited: timeouts, 404s, or
upstream outages are logged and skipped without ever failing an import.
"""

from __future__ import annotations

import json
import os
import re
import tempfile
import threading
import time
import weakref
from collections import defaultdict
from typing import Any
from urllib.parse import urlparse

from beets import config, ui, util
from beets.importer import Action
from beets.plugins import BeetsPlugin

try:
    from beetsplug._utils import art
except ImportError:  # pragma: no cover - beets < 2.11
    from beets import art

USER_AGENT = "Soulbeet/1.0 (+https://github.com/terry90/soulbeet)"
_RETRY_STATUSES = (429, 503)
_PERMANENT_MISS_STATUSES = (400, 404, 410)
_MAX_MB_RETRIES = 2
_MAX_MB_BYTES = 4 * 1024 * 1024
_MAX_MB_CACHE = 256
_MAX_ART_CACHE = 8
_MBID_RE = re.compile(
    r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$",
    re.IGNORECASE,
)

_PRIMARY_TYPE_RANK = {
    "album": 0,
    "ep": 1,
    "single": 2,
    "broadcast": 3,
    "other": 4,
}
_PENALIZED_SECONDARY_TYPES = frozenset(
    {"compilation", "live", "remix", "soundtrack", "dj-mix", "mixtape/street"}
)
_MAX_FALLBACK_RELEASES = 3
_MAX_TAG_LENGTH = 40
_IGNORED_COMMUNITY_TAGS = frozenset(
    {
        "seen live",
        "favorite",
        "favorites",
        "favourite",
        "favourites",
        "my favorite",
        "my favorites",
        "albums i own",
        "owned",
        "vinyl",
        "cd",
        "digital",
        "flac",
        "mp3",
        "fixme",
        "todo",
        "unknown",
        "other",
        "none",
        "misc",
    }
)


def _is_usable_community_tag(name: str) -> bool:
    """Filter out obvious non-genre MusicBrainz folksonomy tags (years, shelf notes)."""
    if len(name) < 2 or len(name) > _MAX_TAG_LENGTH:
        return False
    if name in _IGNORED_COMMUNITY_TAGS:
        return False
    if not any(ch.isalpha() for ch in name):
        return False
    if re.match(r"^(?:19|20)\d{2}s?$", name):
        return False
    return True


def _valid_mbid(value: Any) -> str:
    """Return a normalized lowercase MusicBrainz UUID, or '' if not a valid UUID."""
    if not isinstance(value, str):
        return ""
    cleaned = value.strip().lower()
    return cleaned if _MBID_RE.match(cleaned) else ""


def _format_genre(name: str, title_case: bool) -> str:
    cleaned = " ".join(name.strip().split())
    if not cleaned or not title_case:
        return cleaned
    # Uppercase letters that start a word or follow space, slash, hyphen, or &,
    # without turning apostrophe contractions like "drum'n'bass" into "Drum'N'Bass".
    return re.sub(
        r"(^|[\s/&-])([^\W\d_])",
        lambda m: m.group(1) + m.group(2).upper(),
        cleaned,
    )


def _extract_genres(
    *genre_lists: list[dict[str, Any]] | None,
    limit: int,
    title_case: bool,
    filter_community: bool = False,
) -> list[str]:
    """Merge MusicBrainz genre/tag lists by positive vote count and format them."""
    counts: dict[str, int] = defaultdict(int)
    for entries in genre_lists:
        if not entries:
            continue
        for entry in entries:
            if not isinstance(entry, dict):
                continue
            name = " ".join((entry.get("name") or "").strip().lower().split())
            count = entry.get("count", 0)
            if not name or not isinstance(count, (int, float)) or count <= 0:
                continue
            if filter_community and not _is_usable_community_tag(name):
                continue
            counts[name] += int(count)

    if not counts:
        return []

    ranked = sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))
    if limit > 0:
        ranked = ranked[:limit]
    return [_format_genre(name, title_case) for name, _ in ranked]


def _rank_releases(
    releases: list[dict[str, Any]],
    wanted_release_id: str = "",
    wanted_album: str = "",
    limit: int = _MAX_FALLBACK_RELEASES,
) -> list[tuple[str, str]]:
    """Rank (release_id, release_group_id) candidates from a recording's releases."""
    if not releases:
        return []

    wanted_release_id = _valid_mbid(wanted_release_id)
    wanted_album_norm = " ".join((wanted_album or "").strip().lower().split())

    def release_group_id(rel: dict[str, Any]) -> str:
        rg = rel.get("release-group") or rel.get("release_group") or {}
        return _valid_mbid(rg.get("id")) if isinstance(rg, dict) else ""

    def sort_key(rel: dict[str, Any]) -> tuple[Any, ...]:
        rel_id = _valid_mbid(rel.get("id"))
        title = " ".join((rel.get("title") or "").strip().lower().split())
        status = (rel.get("status") or "").strip().lower()
        date = (rel.get("date") or "9999-99-99").strip() or "9999-99-99"
        rg = rel.get("release-group") or rel.get("release_group") or {}
        if not isinstance(rg, dict):
            rg = {}
        primary = (
            rg.get("primary-type") or rg.get("primary_type") or ""
        ).strip().lower()
        secondaries = {
            s.strip().lower()
            for s in (
                rg.get("secondary-types") or rg.get("secondary_types") or []
            )
            if isinstance(s, str)
        }
        id_mismatch = 0 if (wanted_release_id and rel_id == wanted_release_id) else 1
        album_mismatch = 0 if (wanted_album_norm and title == wanted_album_norm) else 1
        not_official = 0 if status == "official" else 1
        has_penalized_secondary = (
            1 if (secondaries & _PENALIZED_SECONDARY_TYPES) else 0
        )
        primary_rank = _PRIMARY_TYPE_RANK.get(primary, 5)
        no_rg = 0 if _valid_mbid(rg.get("id")) else 1
        return (
            id_mismatch,
            album_mismatch,
            not_official,
            has_penalized_secondary,
            primary_rank,
            no_rg,
            date,
            rel_id,
        )

    valid = [r for r in releases if isinstance(r, dict) and _valid_mbid(r.get("id"))]
    valid.sort(key=sort_key)

    ranked: list[tuple[str, str]] = []
    seen_ids: set[str] = set()
    for rel in valid:
        rel_id = _valid_mbid(rel.get("id"))
        if rel_id in seen_ids:
            continue
        seen_ids.add(rel_id)
        ranked.append((rel_id, release_group_id(rel)))
        if limit > 0 and len(ranked) >= limit:
            break
    return ranked


def _pick_best_release(
    releases: list[dict[str, Any]],
    wanted_release_id: str = "",
    wanted_album: str = "",
) -> tuple[str, str]:
    """Choose the best (release_id, release_group_id) from a recording's releases."""
    ranked = _rank_releases(
        releases,
        wanted_release_id=wanted_release_id,
        wanted_album=wanted_album,
        limit=1,
    )
    return ranked[0] if ranked else ("", "")


def _detect_image_ext(data: bytes) -> str | None:
    """Return '.jpg' or '.png' for valid JPEG/PNG payloads, else None."""
    if data.startswith(b"\xff\xd8\xff"):
        return ".jpg"
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return ".png"
    return None


def _mb_api_root_and_interval() -> tuple[str, float]:
    """Read MusicBrainz host and rate limit from beets' musicbrainz config."""
    try:
        mb = config["musicbrainz"]
        host = mb["host"].as_str() if mb["host"].exists() else "musicbrainz.org"
        https = mb["https"].get(bool) if mb["https"].exists() else False
        ratelimit = mb["ratelimit"].get(int) if mb["ratelimit"].exists() else 1
        interval = (
            mb["ratelimit_interval"].as_number()
            if mb["ratelimit_interval"].exists()
            else 1.0
        )
    except Exception:
        return "https://musicbrainz.org/ws/2", 1.0

    host = (host or "").strip().rstrip("/") or "musicbrainz.org"
    if host.startswith(("http://", "https://")):
        base = host
    else:
        scheme = "https" if https else "http"
        base = f"{scheme}://{host}"

    parsed = urlparse(base)
    hostname = parsed.hostname or ""
    per_req = float(interval) / max(int(ratelimit), 1)
    if hostname == "musicbrainz.org" or hostname.endswith(".musicbrainz.org"):
        base = parsed._replace(scheme="https").geturl()
        per_req = max(per_req, 1.0)
    return f"{base}/ws/2", max(per_req, 0.0)


def _retry_delay(resp, attempt: int) -> float:
    raw = resp.headers.get("Retry-After")
    if raw:
        try:
            val = float(raw.strip())
            if val > 0:
                return min(max(val, 1.0), 10.0)
        except ValueError:
            pass
    return min(2.0 * (attempt + 1), 4.0)


def _first_artist_id(recording: dict[str, Any]) -> str:
    credits = recording.get("artist-credit") or recording.get("artist_credit") or []
    for credit in credits:
        if not isinstance(credit, dict):
            continue
        artist = credit.get("artist")
        if isinstance(artist, dict):
            mbid = _valid_mbid(artist.get("id"))
            if mbid:
                return mbid
    return ""


def _read_capped_bytes(resp, max_bytes: int) -> bytes | None:
    chunks: list[bytes] = []
    total = 0
    for chunk in resp.iter_content(chunk_size=65536):
        if not chunk:
            continue
        total += len(chunk)
        if max_bytes > 0 and total > max_bytes:
            return None
        chunks.append(chunk)
    return b"".join(chunks)


def _should_write(session) -> bool:
    return bool(ui.should_write() and session.config["write"])


class MBEnrichPlugin(BeetsPlugin):
    def __init__(self) -> None:
        super().__init__()
        self.config.add(
            {
                "auto": True,
                "genres": True,
                "fallback_tags": True,
                "genre_count": 4,
                "title_case": True,
                "singleton_art": True,
                "album_art_fallback": True,
                "art_size": 500,
                "max_art_bytes": 5 * 1024 * 1024,
                "timeout": 10,
                "caa_url": "https://coverartarchive.org",
            }
        )
        self._lock = threading.Lock()
        self._rate_lock = threading.Lock()
        self._session = None
        self._next_mb_at = 0.0
        self._mb_cache: dict[tuple[str, str, str], dict[str, Any] | None] = {}
        self._art_cache: dict[str, tuple[str, bytes]] = {}
        self._art_misses: set[str] = set()
        self._pending_art: weakref.WeakKeyDictionary[Any, tuple[str, bytes]] = (
            weakref.WeakKeyDictionary()
        )
        self._pending_album_art: dict[int, tuple[str, str]] = {}

        if self.config["auto"].get(bool):
            self.import_stages = [self._enrich_stage]
            self.register_listener("import_task_files", self._embed_pending_art)
            self.register_listener("album_imported", self._on_album_imported)

    def _http(self):
        with self._lock:
            if self._session is None:
                import requests

                session = requests.Session()
                session.headers.update({"User-Agent": USER_AGENT})
                self._session = session
            return self._session

    def _wait_mb_slot(self, min_interval: float) -> None:
        if min_interval <= 0:
            return
        with self._rate_lock:
            now = time.monotonic()
            if self._next_mb_at == 0.0:
                # MusicBrainzPlugin just queried MB before our import stage ran;
                # space our first call by one interval to avoid an immediate 503.
                slot = now + min_interval
            else:
                slot = max(now, self._next_mb_at)
            self._next_mb_at = slot + min_interval
        wait = slot - now
        if wait > 0:
            time.sleep(wait)

    def _mb_get(self, entity: str, mbid: str, inc: str) -> dict[str, Any] | None:
        mbid = _valid_mbid(mbid)
        if not mbid:
            return None

        cache_key = (entity, mbid, inc)
        with self._lock:
            if cache_key in self._mb_cache:
                return self._mb_cache[cache_key]

        api_root, min_interval = _mb_api_root_and_interval()
        timeout = float(self.config["timeout"].as_number())
        url = f"{api_root}/{entity}/{mbid}"
        params = {"inc": inc, "fmt": "json"}
        session = self._http()

        result: dict[str, Any] | None = None
        cacheable = False
        for attempt in range(_MAX_MB_RETRIES + 1):
            self._wait_mb_slot(min_interval)

            try:
                with session.get(
                    url, params=params, timeout=timeout, stream=True
                ) as resp:
                    status = resp.status_code
                    if status == 200:
                        raw = _read_capped_bytes(resp, _MAX_MB_BYTES)
                        if raw is None:
                            self._log.warning(
                                "MusicBrainz response {}/{} exceeded {} bytes",
                                entity,
                                mbid,
                                _MAX_MB_BYTES,
                            )
                            cacheable = True
                            break
                        try:
                            data = json.loads(raw.decode("utf-8"))
                            if isinstance(data, dict):
                                result = data
                                cacheable = True
                        except (UnicodeDecodeError, ValueError) as exc:
                            self._log.warning(
                                "MusicBrainz JSON decode {}/{} failed: {}",
                                entity,
                                mbid,
                                exc,
                            )
                        break
                    if status in _RETRY_STATUSES and attempt < _MAX_MB_RETRIES:
                        time.sleep(_retry_delay(resp, attempt))
                        continue
                    if status in _PERMANENT_MISS_STATUSES:
                        cacheable = True
                    if status == 404:
                        self._log.debug(
                            "MusicBrainz lookup {}/{} returned HTTP 404",
                            entity,
                            mbid,
                        )
                    else:
                        self._log.warning(
                            "MusicBrainz lookup {}/{} returned HTTP {}",
                            entity,
                            mbid,
                            status,
                        )
                    break
            except Exception as exc:
                self._log.warning(
                    "MusicBrainz lookup {}/{} failed: {}", entity, mbid, exc
                )
                break

        if cacheable:
            with self._lock:
                if (
                    len(self._mb_cache) >= _MAX_MB_CACHE
                    and cache_key not in self._mb_cache
                ):
                    self._mb_cache.clear()
                self._mb_cache[cache_key] = result
        return result

    def _download_caa_image(self, url: str) -> tuple[str, bytes] | None:
        with self._lock:
            if url in self._art_cache:
                return self._art_cache[url]
            if url in self._art_misses:
                return None

        timeout = float(self.config["timeout"].as_number())
        max_bytes = int(self.config["max_art_bytes"].get(int))
        session = self._http()
        image: tuple[str, bytes] | None = None
        cacheable = False

        try:
            with session.get(url, timeout=timeout, stream=True) as resp:
                status = resp.status_code
                if status == 200:
                    cacheable = True
                    payload = _read_capped_bytes(resp, max_bytes)
                    if payload is None:
                        self._log.warning(
                            "Skipping oversized cover art (> {} bytes): {}",
                            max_bytes,
                            url,
                        )
                    else:
                        ext = _detect_image_ext(payload)
                        if ext is not None:
                            image = (ext, payload)
                        else:
                            self._log.warning(
                                "Ignoring non-JPEG/PNG cover art payload from {}",
                                url,
                            )
                else:
                    if status in _PERMANENT_MISS_STATUSES:
                        cacheable = True
                    if status == 404:
                        self._log.debug(
                            "Cover Art Archive {} returned HTTP 404",
                            url,
                        )
                    else:
                        self._log.warning(
                            "Cover Art Archive {} returned HTTP {}",
                            url,
                            status,
                        )
        except Exception as exc:
            self._log.warning("Cover Art Archive fetch {} failed: {}", url, exc)

        if cacheable:
            with self._lock:
                if image is None:
                    if len(self._art_misses) >= _MAX_MB_CACHE:
                        self._art_misses.clear()
                    self._art_misses.add(url)
                else:
                    if len(self._art_cache) >= _MAX_ART_CACHE and url not in self._art_cache:
                        self._art_cache.clear()
                    self._art_cache[url] = image
        return image

    def _fetch_caa_art(
        self, release_id: str, release_group_id: str
    ) -> tuple[str, bytes] | None:
        release_id = _valid_mbid(release_id)
        release_group_id = _valid_mbid(release_group_id)
        caa_base = self.config["caa_url"].as_str().rstrip("/")
        art_size = int(self.config["art_size"].get(int))

        urls: list[str] = []
        if release_id:
            if art_size > 0:
                urls.append(f"{caa_base}/release/{release_id}/front-{art_size}")
            urls.append(f"{caa_base}/release/{release_id}/front")
        if release_group_id:
            if art_size > 0:
                urls.append(
                    f"{caa_base}/release-group/{release_group_id}/front-{art_size}"
                )
            urls.append(f"{caa_base}/release-group/{release_group_id}/front")

        for url in urls:
            result = self._download_caa_image(url)
            if result is not None:
                return result
        return None

    def _genre_settings(self) -> tuple[int, bool, bool]:
        return (
            int(self.config["genre_count"].get(int)),
            bool(self.config["title_case"].get(bool)),
            bool(self.config["fallback_tags"].get(bool)),
        )

    def _has_embedded_art(self, item) -> bool:
        try:
            return bool(art.get_art(self._log, item))
        except Exception as exc:
            self._log.debug("Could not inspect existing art: {}", exc)
            return False

    def _enrich_album(self, session, task) -> None:
        album = task.album
        if album is None:
            return

        mb_albumid = _valid_mbid(album.get("mb_albumid"))
        mb_rgid = _valid_mbid(album.get("mb_releasegroupid"))
        mb_artistid = _valid_mbid(album.get("mb_albumartistid"))

        want_genres = bool(self.config["genres"].get(bool)) and not album.get("genres")
        if want_genres:
            limit, title_case, fallback_tags = self._genre_settings()
            tag_inc = "genres+tags" if fallback_tags else "genres"
            genres: list[str] = []
            tag_buckets: list[list[dict[str, Any]]] = []

            rg_checked = False
            if mb_albumid:
                rel = self._mb_get(
                    "release", mb_albumid, f"{tag_inc}+release-groups"
                )
                if rel:
                    rg = rel.get("release-group") or rel.get("release_group") or {}
                    if isinstance(rg, dict):
                        mb_rgid = mb_rgid or _valid_mbid(rg.get("id"))
                        rg_checked = "genres" in rg
                    genres = _extract_genres(
                        rel.get("genres"),
                        rg.get("genres") if isinstance(rg, dict) else None,
                        limit=limit,
                        title_case=title_case,
                    )
                    if not genres and fallback_tags:
                        combined_tags = list(rel.get("tags") or [])
                        if isinstance(rg, dict):
                            combined_tags.extend(rg.get("tags") or [])
                        if combined_tags:
                            tag_buckets.append(combined_tags)

            if not genres and mb_rgid and not rg_checked:
                rg = self._mb_get("release-group", mb_rgid, tag_inc)
                if rg:
                    genres = _extract_genres(
                        rg.get("genres"), limit=limit, title_case=title_case
                    )
                    if not genres and fallback_tags and rg.get("tags"):
                        tag_buckets.append(list(rg.get("tags") or []))

            if not genres and mb_artistid:
                artist = self._mb_get("artist", mb_artistid, tag_inc)
                if artist:
                    genres = _extract_genres(
                        artist.get("genres"), limit=limit, title_case=title_case
                    )
                    if not genres and fallback_tags and artist.get("tags"):
                        tag_buckets.append(list(artist.get("tags") or []))

            if not genres and fallback_tags:
                for bucket in tag_buckets:
                    genres = _extract_genres(
                        bucket,
                        limit=limit,
                        title_case=title_case,
                        filter_community=True,
                    )
                    if genres:
                        break

            if genres:
                self._log.info("Setting MusicBrainz album genres: {}", genres)
                album.genres = genres
                # Store album genres without overwriting existing per-track genres;
                # only fill items whose own genres list is empty.
                album.store(inherit=False)
                for item in task.imported_items():
                    if not item.get("genres", with_album=False):
                        item.genres = list(genres)
                        item.store()

        want_album_art = (
            bool(self.config["album_art_fallback"].get(bool))
            and _should_write(session)
            and not session.config["pretend"]
        )
        if want_album_art and album.id is not None:
            items = list(task.imported_items())
            if any(not self._has_embedded_art(it) for it in items):
                with self._lock:
                    if len(self._pending_album_art) >= _MAX_MB_CACHE:
                        self._pending_album_art.clear()
                    self._pending_album_art[album.id] = (mb_albumid, mb_rgid)

    def _enrich_singleton(self, session, task) -> None:
        item = task.item
        if item is None:
            return

        want_genres = bool(self.config["genres"].get(bool)) and not item.get(
            "genres", with_album=False
        )
        want_art = (
            bool(self.config["singleton_art"].get(bool))
            and _should_write(session)
            and not session.config["pretend"]
        )
        if want_art:
            try:
                if art.get_art(self._log, item):
                    want_art = False
            except Exception as exc:
                self._log.debug("Could not inspect existing art: {}", exc)

        if not want_genres and not want_art:
            return

        limit, title_case, fallback_tags = self._genre_settings()
        tag_inc = "genres+tags" if fallback_tags else "genres"

        mb_trackid = _valid_mbid(item.get("mb_trackid"))
        item_rel = _valid_mbid(item.get("mb_albumid"))
        item_rg = _valid_mbid(item.get("mb_releasegroupid"))
        artist_id = _valid_mbid(item.get("mb_artistid"))

        def merge_item_release(
            ranked: list[tuple[str, str]],
        ) -> list[tuple[str, str]]:
            merged = list(ranked)
            if item_rel or item_rg:
                if (
                    item_rel
                    and merged
                    and merged[0][0] == item_rel
                ):
                    if not merged[0][1] and item_rg:
                        merged[0] = (item_rel, item_rg)
                else:
                    merged = [(item_rel, item_rg)] + [
                        pair for pair in merged if pair != (item_rel, item_rg)
                    ]
            return merged[:_MAX_FALLBACK_RELEASES]

        rec_fetched = False
        rec_genres: list[dict[str, Any]] | None = None
        rec_tags: list[dict[str, Any]] | None = None
        release_candidates: list[tuple[str, str]] = []
        if mb_trackid and (want_genres or (want_art and not item_rel and not item_rg)):
            rec_fetched = True
            rec = self._mb_get(
                "recording",
                mb_trackid,
                f"artists+releases+release-groups+{tag_inc}",
            )
            if rec:
                rec_genres = rec.get("genres")
                rec_tags = rec.get("tags")
                if not artist_id:
                    artist_id = _first_artist_id(rec)
                release_candidates = _rank_releases(
                    rec.get("releases") or [],
                    wanted_release_id=item_rel,
                    wanted_album=item.get("album") or "",
                )

        release_candidates = merge_item_release(release_candidates)

        if want_genres:
            genres = _extract_genres(
                rec_genres, limit=limit, title_case=title_case
            )
            tag_buckets: list[list[dict[str, Any]]] = []
            if not genres and fallback_tags and rec_tags:
                tag_buckets.append(list(rec_tags))

            checked_rgs: set[str] = set()
            seen_rels: set[str] = set()
            for idx, (cand_rel, cand_rg) in enumerate(release_candidates):
                if genres:
                    break
                rg_checked = False
                if cand_rel and cand_rel not in seen_rels:
                    seen_rels.add(cand_rel)
                    rel = self._mb_get(
                        "release", cand_rel, f"{tag_inc}+release-groups"
                    )
                    if rel:
                        rg = rel.get("release-group") or rel.get("release_group") or {}
                        if isinstance(rg, dict):
                            resolved_rg = cand_rg or _valid_mbid(rg.get("id"))
                            if resolved_rg and resolved_rg != cand_rg:
                                cand_rg = resolved_rg
                                release_candidates[idx] = (cand_rel, cand_rg)
                            rg_checked = "genres" in rg
                            if rg_checked and cand_rg:
                                checked_rgs.add(cand_rg)
                        genres = _extract_genres(
                            rel.get("genres"),
                            rg.get("genres") if isinstance(rg, dict) else None,
                            limit=limit,
                            title_case=title_case,
                        )
                        if not genres and fallback_tags:
                            combined_tags = list(rel.get("tags") or [])
                            if isinstance(rg, dict):
                                combined_tags.extend(rg.get("tags") or [])
                            if combined_tags:
                                tag_buckets.append(combined_tags)
                if not genres and cand_rg and not rg_checked and cand_rg not in checked_rgs:
                    checked_rgs.add(cand_rg)
                    rg = self._mb_get("release-group", cand_rg, tag_inc)
                    if rg:
                        genres = _extract_genres(
                            rg.get("genres"), limit=limit, title_case=title_case
                        )
                        if not genres and fallback_tags and rg.get("tags"):
                            tag_buckets.append(list(rg.get("tags") or []))

            if not genres and artist_id:
                artist = self._mb_get("artist", artist_id, tag_inc)
                if artist:
                    genres = _extract_genres(
                        artist.get("genres"), limit=limit, title_case=title_case
                    )
                    if not genres and fallback_tags and artist.get("tags"):
                        tag_buckets.append(list(artist.get("tags") or []))

            if not genres and fallback_tags:
                for bucket in tag_buckets:
                    genres = _extract_genres(
                        bucket,
                        limit=limit,
                        title_case=title_case,
                        filter_community=True,
                    )
                    if genres:
                        break

            if genres:
                self._log.info("Setting MusicBrainz track genres: {}", genres)
                item.genres = genres
                item.store()

        if want_art:
            fetched: tuple[str, bytes] | None = None
            tried_caa_rels: set[str] = set()
            tried_caa_rgs: set[str] = set()

            def try_caa_candidates(
                candidates: list[tuple[str, str]],
            ) -> tuple[str, bytes] | None:
                for cand_rel, cand_rg in candidates:
                    rel_to_try = (
                        cand_rel if (cand_rel and cand_rel not in tried_caa_rels) else ""
                    )
                    rg_to_try = (
                        cand_rg if (cand_rg and cand_rg not in tried_caa_rgs) else ""
                    )
                    if rel_to_try:
                        tried_caa_rels.add(rel_to_try)
                    if rg_to_try:
                        tried_caa_rgs.add(rg_to_try)
                    if rel_to_try or rg_to_try:
                        art_found = self._fetch_caa_art(rel_to_try, rg_to_try)
                        if art_found is not None:
                            return art_found
                    if cand_rel and not cand_rg:
                        rel = self._mb_get("release", cand_rel, "release-groups")
                        if rel:
                            rg = rel.get("release-group") or rel.get("release_group") or {}
                            if isinstance(rg, dict):
                                cand_rg = _valid_mbid(rg.get("id"))
                        if cand_rg and cand_rg not in tried_caa_rgs:
                            tried_caa_rgs.add(cand_rg)
                            art_found = self._fetch_caa_art("", cand_rg)
                            if art_found is not None:
                                return art_found
                return None

            if release_candidates:
                fetched = try_caa_candidates(release_candidates)
            if fetched is None and mb_trackid and not rec_fetched:
                rec = self._mb_get("recording", mb_trackid, "releases+release-groups")
                if rec:
                    fallback_candidates = _rank_releases(
                        rec.get("releases") or [],
                        wanted_release_id=item_rel,
                        wanted_album=item.get("album") or "",
                    )
                    fetched = try_caa_candidates(fallback_candidates)
            if fetched is not None:
                with self._lock:
                    self._pending_art[task] = fetched

    def _enrich_stage(self, session, task) -> None:
        if task.skip or session.config["pretend"]:
            return
        if not getattr(task, "apply", True) and getattr(
            task, "choice_flag", None
        ) != Action.RETAG:
            return
        match = getattr(task, "match", None)
        info = getattr(match, "info", None)
        data_source = (getattr(info, "data_source", None) or "").strip()
        if data_source and data_source.lower() not in ("musicbrainz", "acoustid"):
            return

        if task.is_album:
            self._enrich_album(session, task)
        else:
            self._enrich_singleton(session, task)

    def _on_album_imported(self, lib, album) -> None:
        if album is None or album.id is None:
            return
        with self._lock:
            album_mbids = self._pending_album_art.pop(album.id, None)
        if album_mbids is None:
            return

        mb_albumid, mb_rgid = album_mbids
        missing = [it for it in album.items() if not self._has_embedded_art(it)]
        if not missing:
            return

        artpath = album.artpath
        if artpath and os.path.isfile(util.syspath(artpath)):
            art_bytes_path = util.bytestring_path(artpath)
            for item in missing:
                try:
                    art.embed_item(self._log, item, art_bytes_path, ifempty=True)
                except Exception as exc:
                    self._log.warning("Could not embed album cover art: {}", exc)
            # Re-check in case artpath was an unsupported format (e.g., WebP) that
            # art.embed_item silently skipped; fall back to CAA if tracks still lack art.
            missing = [it for it in missing if not self._has_embedded_art(it)]
            if not missing:
                return

        if not mb_albumid and not mb_rgid:
            return

        fetched = self._fetch_caa_art(mb_albumid, mb_rgid)
        if fetched is None and mb_albumid and not mb_rgid:
            rel = self._mb_get("release", mb_albumid, "release-groups")
            if rel:
                rg = rel.get("release-group") or rel.get("release_group") or {}
                if isinstance(rg, dict):
                    mb_rgid = _valid_mbid(rg.get("id"))
            if mb_rgid:
                fetched = self._fetch_caa_art("", mb_rgid)
        if fetched is None:
            return

        ext, payload = fetched
        tmp_path = None
        try:
            with tempfile.NamedTemporaryFile(
                prefix="soulbeet-art-",
                suffix=ext,
                delete=False,
            ) as fh:
                fh.write(payload)
                tmp_path = fh.name
            art_bytes_path = util.bytestring_path(tmp_path)
            embedded = 0
            for item in missing:
                try:
                    art.embed_item(self._log, item, art_bytes_path, ifempty=True)
                    embedded += 1
                except Exception as exc:
                    self._log.warning("Could not embed album cover art: {}", exc)
            if embedded:
                self._log.info(
                    "Embedded Cover Art Archive artwork into {} album track(s)",
                    embedded,
                )
        except Exception as exc:
            self._log.warning("Could not prepare album cover art: {}", exc)
        finally:
            if tmp_path:
                try:
                    os.unlink(tmp_path)
                except OSError:
                    pass

    def _embed_pending_art(self, session, task) -> None:
        with self._lock:
            staged = self._pending_art.pop(task, None)
        if staged is None:
            return

        if (
            task.skip
            or task.is_album
            or task.item is None
            or session.config["pretend"]
            or not _should_write(session)
        ):
            return

        ext, payload = staged
        tmp_path = None
        try:
            with tempfile.NamedTemporaryFile(
                prefix="soulbeet-art-",
                suffix=ext,
                delete=False,
            ) as fh:
                fh.write(payload)
                tmp_path = fh.name
            art.embed_item(
                self._log,
                task.item,
                util.bytestring_path(tmp_path),
                ifempty=True,
            )
            self._log.info(
                "Embedded singleton cover art ({} bytes)", len(payload)
            )
        except Exception as exc:
            self._log.warning("Could not embed singleton cover art: {}", exc)
        finally:
            if tmp_path:
                try:
                    os.unlink(tmp_path)
                except OSError:
                    pass
