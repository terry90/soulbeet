# Navidrome compatibility

## What changed in 0.66

**A listener can see a song without knowing where the server stores it.** Navidrome 0.66.0 deliberately hides absolute library paths from non-admin accounts. This affects the native `GET /api/song` endpoint. A successful Subsonic ping or playback request does not exercise that endpoint.

These are illustrative excerpts from the same song record. Both accounts have access to the song. The first is a regular listener.

```json
{"id":"s1","libraryId":1,"path":"Audio/01.flac","size":12000}
```

An administrator also receives the library root.

```json
{"id":"s1","libraryId":1,"path":"Audio/01.flac","size":12000,"libraryPath":"/music"}
```

The [media file repository](https://github.com/navidrome/navidrome/blob/v0.66.0/persistence/mediafile_repository.go#L545-L557) calls [`hideServerPath`](https://github.com/navidrome/navidrome/blob/v0.66.0/persistence/sql_base_repository.go#L68-L74) for both single records and lists. The [JSON model](https://github.com/navidrome/navidrome/blob/v0.66.0/model/mediafile.go#L36) omits the empty field. See [Navidrome #6710](https://github.com/navidrome/navidrome/pull/6710) for the library change and [#6712](https://github.com/navidrome/navidrome/pull/6712) for related changes to playlists, errors and scan status.

## Why Soulbeet 1.0.0 failed

In [Soulbeet #336](https://github.com/terry90/soulbeet/issues/336), the import succeeded and Navidrome indexed the file. Navidrome returned HTTP 200, but [the 1.0.0 decoder](https://github.com/terry90/soulbeet/blob/v1.0.0/lib/soulbeet/src/navidrome/models.rs#L537-L545) required `libraryPath`. One missing field invalidated the entire page. Soulbeet reported `navidrome_unreachable` with “Unreadable Navidrome response: error decoding response body”. The index wait kept looking for a song already present. Discovery, seasonal mixes, ratings sync and Library Care could also lose access to the catalog.

Making the field optional only solves decoding. Requiring a successful folder lookup immediately afterwards still breaks standalone installs. On 0.66.0 a regular listener can get HTTP 200 from `/api/song` and HTTP 403 from `/api/library` in the same session.

**Keep listeners on their regular accounts.** Reimporting the file or granting everyone admin access is unnecessary. Avoid pointing an older Navidrome binary at a database already upgraded by 0.66. Its [timestamp migration](https://github.com/navidrome/navidrome/blob/v0.66.0/db/migrations/20261210195531_store_timestamps_as_unix_millis.go) changes stored timestamps to Unix milliseconds. The issue reporter found that 0.65 could no longer read the upgraded database.

## How Soulbeet handles it

| Operation | Evidence Soulbeet uses | When the root is hidden |
| --- | --- | --- |
| Read the catalog, history and ratings | The listener’s own song response | Keep the song, library ID, relative path and listener-specific fields. |
| [Check library again](download-backends.md) | The imported file’s size and matching path components in the listener’s results | Mark the import listed when it matches. This check grants no permission to modify a file. |
| Place a seasonal playlist | A single matching staged file with a safe path, matching size and modification time | Use the verified location for that playlist without saving a permanent folder mapping. |
| Inspect, replace, move or delete files | A current local root, file checks and the caller’s folder permissions | Withhold unresolved file details and leave unverifiable files in place. Defer pending Discovery actions whose target is uncertain. |

The [native client](../lib/soulbeet/src/navidrome/client.rs) accepts an omitted, null or empty root. For songs already visible to the listener, a [configured service account](configuration.md#multi-user-navidrome-admin-service-account) on the same server can resolve `libraryId` through `GET /api/library`. A full listing needs at most one such lookup. A denied lookup or an unknown ID leaves the root unresolved. Failures reading the songs themselves still surface.

The [file checks](../api/src/core/delete_guard/paths.rs) distinguish Navidrome’s root from Soulbeet’s local mount. A learned mapping needs a matching current server path. With a hidden root, only an explicit, unambiguous `NAVIDROME_MUSIC_PATH` for the default library (ID 1) can supply the mount. Joining a relative path to an empty root would silently resolve it against the process working directory.

## Guidance for another library backend

These are compatibility goals for an adapter. The internal API and storage layout can change. In particular, a backend can provide a stable file handle instead of exposing a server path.

- **Keep identity separate from location.** Scope song and library IDs to the server. Two libraries can both contain `Audio/01.flac`. Keep ratings, stars and play history scoped to the listener. Treat a local file location as optional.
- **Keep authority separate from visibility.** Ask the listener’s account which songs it can see. Resolve locations only for those songs. A service credential or a matching filename alone cannot authorize an edit. Apply [the deletion checks](mcp.md#what-every-deletion-checks) at the point of use.
- **Keep catalog reads useful during a partial failure.** Distinguish an unavailable folder, a missing song, a failed request and a malformed page. Invalidate resolved locations when credentials or mappings change. Do not copy privileged paths into listener responses.

## Regression checks

Use two disposable Navidrome 0.66.0 libraries. Give the listener access to the first and the admin access to both. Put a different track at `Audio/01.flac` in each library. In the reproduction for #336 the admin saw two songs. The listener saw one, even with the service account enabled.

1. With no service account or mount, open Discovery, sync ratings and run Library Care. Check `GET /api/discovery/contextual-mixes` and `POST /api/navidrome/sync-ratings`. Both returned 409 on Soulbeet 1.0.0 and should return 200. Ratings sync should count one song. The admin-only song must stay absent.
2. With a previously missed import now indexed, run **Check library again** twice. A 200 from `POST /api/downloads/check-library` only acknowledges the request. Verify the import reaches `listed`, no new scan or import starts and file contents and modification time stay unchanged.
3. Configure the service account, then remove it without restarting. Only the folder lookup should use admin credentials for these reads. Repeat with a denied lookup and an unknown library ID. The catalog should still load.
4. Try an explicit default mount, then a conflicting mapping and two libraries with the same relative filename. Only a verified target may expose local details or receive file changes. Confirm that an unresolved file is neither reported as definitely untracked nor removed during migration.

Run the [provider and server tests](development.md#choosing-checks). Start with [native responses](../lib/soulbeet/src/navidrome/client.rs), [import checks](../api/src/core/index.rs), [Discovery placement](../api/src/core/discovery.rs), [ratings](../api/src/core/ratings.rs) and [Library Care](../api/src/core/tracks/audit.rs).
