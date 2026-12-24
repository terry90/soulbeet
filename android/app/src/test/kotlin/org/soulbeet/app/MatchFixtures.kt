package org.soulbeet.app

import org.soulbeet.core.FfiImportTags
import org.soulbeet.core.FfiMatchCandidate
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiTrackFit

internal fun edition(
    id: String,
    source: String = "MusicBrainz",
    title: String = "Night Garden",
    disambig: String? = "Studio edition",
    matched: Int = 4,
    difference: String? = null,
) = FfiMatchCandidate(
    dataSource = source, id = id, artist = "Hollow Pines", title = title, album = null, year = 2021u,
    country = "US", disambig = disambig, difference = difference, lengthSecs = null,
    tracks = FfiTrackFit(matched = matched.toUInt(), total = 5u, extraFiles = 0u),
)

internal fun recording(id: String, album: String?, year: Int, country: String, difference: String? = null) =
    FfiMatchCandidate(
        dataSource = "MusicBrainz", id = id, artist = "Hollow Pines", title = "Cold Frame", album = album,
        year = year.toUInt(), country = country, disambig = null, difference = difference, lengthSecs = 221u,
        tracks = null,
    )

internal fun matches(
    vararg candidates: FfiMatchCandidate,
    kind: FfiMatchKind = FfiMatchKind.ALBUM,
    missingTags: Boolean = false,
    tags: FfiImportTags = FfiImportTags("Hollow Pines", "", "Night Garden", "2021"),
    job: String? = null,
) = FfiMatchChoices(
    kind = kind, candidates = candidates.toList(), missingTags = missingTags,
    canSeparate = kind == FfiMatchKind.ALBUM, tags = tags, job = job,
)
