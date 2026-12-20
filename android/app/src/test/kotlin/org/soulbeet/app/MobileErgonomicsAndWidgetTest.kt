package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.ui.screens.NOW_PLAYING_TWO_PANE_MAX_ARTWORK_DP
import org.soulbeet.app.ui.screens.computeNowPlayingArtworkSizeDp
import org.soulbeet.app.ui.screens.isCleartextNonPrivateUrl
import org.soulbeet.app.ui.screens.NowPlayingLayoutMode
import org.soulbeet.app.ui.screens.nowPlayingLayoutMode
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.app.widget.WidgetPlaybackSnapshot
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.OfflineSyncWorker
import org.soulbeet.media.SleepTimerMode
import org.soulbeet.media.SleepTimerState

class MobileErgonomicsAndWidgetTest {

    private fun track(
        id: String,
        title: String,
        starred: Boolean = false,
        rating: Long = 0L,
        playCount: Long = 0L,
    ) = FfiTrack(
        id = id,
        title = title,
        artistId = "ar-1",
        artistName = "Khruangbin",
        albumId = "al-1",
        albumName = "Mordechai",
        trackNumber = 1L,
        discNumber = 1L,
        durationSecs = 210L,
        year = 2020L,
        genre = "Psychedelic Funk",
        bitRate = 1000L,
        suffix = "flac",
        contentType = "audio/flac",
        sizeBytes = 25_000_000L,
        coverArtId = "cov-1",
        path = "/music/khruangbin/time.flac",
        starred = starred,
        userRating = rating,
        playCount = playCount,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = false,
        rgTrackGain = null,
        rgAlbumGain = null,
        rgTrackPeak = null,
        rgAlbumPeak = null,
        updatedAt = 0L,
    )

    @Test
    fun computeArtistTopTracksRanksByStarredRatingPlayCountThenTitle() {
        val tracks = listOf(
            track("1", "Zebra", starred = false, rating = 0L, playCount = 50),
            track("2", "Starred Hit", starred = true, rating = 5L, playCount = 10),
            track("3", "High Rated", starred = false, rating = 4L, playCount = 2),
            track("4", "Starred Low", starred = true, rating = 0L, playCount = 1),
            track("5", "Mid Play", starred = false, rating = 0L, playCount = 20),
            track("6", "Quiet Cut", starred = false, rating = 0L, playCount = 1),
        )
        val top5 = computeArtistTopTracks(tracks, limit = 5)
        assertEquals(listOf("2", "4", "3", "1", "5"), top5.map { it.id })
    }

    @Test
    fun newUserDefaultsUseSmartAutoAndSensibleAutoPins() {
        val cfg = PersistedAppConfig()
        assertEquals(OfflineSyncWorker.PROFILE_AUTO, cfg.qualityProfileKey)
        assertTrue(cfg.autoPinDriveMix)
        assertTrue(cfg.autoPinStarred)
        assertFalse(cfg.autoPinWeeklyRadar)
        assertFalse(cfg.autoPinActiveSeasonal)
        assertTrue(cfg.wifiOnlyAutoCache)
    }

    @Test
    fun widgetSnapshotIgnoresPositionTicksAndDownsamplesLargeArt() {
        val base = MediaPlaybackUiState(
            currentTrackId = "t-1",
            title = "Time (You and I)",
            artist = "Khruangbin",
            coverArtId = "cov-1",
            isPlaying = true,
            positionMs = 1_000L,
            isPendingDiscovery = true,
            sleepTimer = SleepTimerState(mode = SleepTimerMode.DURATION, remainingSeconds = 605L),
        )
        val snap1 = SoulbeetWidgetUpdater.mapPlaybackState(base, isSignedIn = true, coverArtPath = "/tmp/a.jpg")
        val snap2 = SoulbeetWidgetUpdater.mapPlaybackState(
            base.copy(positionMs = 45_500L),
            isSignedIn = true,
            coverArtPath = "/tmp/a.jpg",
        )
        assertEquals(snap1, snap2)
        assertEquals("11m", snap1.sleepTimerBadge)

        assertEquals(1, SoulbeetWidgetUpdater.computeInSampleSize(256, 256, 256))
        assertEquals(8, SoulbeetWidgetUpdater.computeInSampleSize(2048, 2048, 256))
        assertEquals(4, SoulbeetWidgetUpdater.computeInSampleSize(1024, 768, 256))
    }

    @Test
    fun nowPlayingArtworkFitsCompact640dpViewportWithDiscoveryBadge() {
        // On a 360x640dp screen with top bar + bottom stack leaving ~210dp middle slot
        val artworkDp = computeNowPlayingArtworkSizeDp(
            availableWidthDp = 320f,
            availableHeightDp = 210f,
            isPendingDiscovery = true,
        )
        assertTrue("Artwork should stay cleanly visible on compact screens", artworkDp in 150f..200f)
    }

    @Test
    fun nowPlayingPicksTheLayoutFromTheScreenShape() {
        // Unihertz Titan 2 Elite: 1076x1200 px at 290 dpi, about 594x570dp below the status bar.
        assertEquals(NowPlayingLayoutMode.Square, nowPlayingLayoutMode(594f, 570f))
        // Open book-style foldable.
        assertEquals(NowPlayingLayoutMode.Square, nowPlayingLayoutMode(700f, 780f))
        // Phone in landscape and landscape tablet.
        assertEquals(NowPlayingLayoutMode.SideBySide, nowPlayingLayoutMode(800f, 360f))
        assertEquals(NowPlayingLayoutMode.SideBySide, nowPlayingLayoutMode(1280f, 800f))
        // Normal phone, small square phone (about 400x400dp) and portrait tablet.
        assertEquals(NowPlayingLayoutMode.Column, nowPlayingLayoutMode(411f, 860f))
        assertEquals(NowPlayingLayoutMode.Column, nowPlayingLayoutMode(400f, 400f))
        assertEquals(NowPlayingLayoutMode.Column, nowPlayingLayoutMode(800f, 1232f))
    }

    @Test
    fun nowPlayingWideLayoutsLetTheArtworkGrowPastTheColumnCap() {
        // Single column keeps the 300dp cap.
        assertEquals(300f, computeNowPlayingArtworkSizeDp(420f, 700f, false), 0.01f)
        // Two panes on an open foldable: the artwork fills its pane.
        assertEquals(
            420f,
            computeNowPlayingArtworkSizeDp(420f, 700f, false, NOW_PLAYING_TWO_PANE_MAX_ARTWORK_DP),
            0.01f,
        )
        // Titan 2 left pane (about 240x500dp): limited by the pane width.
        assertEquals(
            240f,
            computeNowPlayingArtworkSizeDp(240f, 500f, false, NOW_PLAYING_TWO_PANE_MAX_ARTWORK_DP),
            0.01f,
        )
    }

    @Test
    fun widgetUpdaterPreservesPersistedTrackOnEmptySignedInWakeupAndClearsOnSignOut() {
        val existing = WidgetPlaybackSnapshot(
            isSignedIn = true,
            trackId = "t-42",
            title = "Midnight City",
            artist = "M83",
            coverArtId = "cov-42",
            coverArtPath = "/tmp/art.jpg",
            isPlaying = true,
            isPendingDiscovery = true,
            isStarred = false,
            sleepTimerBadge = "15m",
        )
        val wakeupEmpty = WidgetPlaybackSnapshot(isSignedIn = true)
        val mergedWakeup = SoulbeetWidgetUpdater.resolveMergedSnapshot(
            existing = existing,
            incoming = wakeupEmpty,
            preserveTrackIfEmpty = true,
        )
        assertEquals("t-42", mergedWakeup.trackId)
        assertEquals("Midnight City", mergedWakeup.title)
        assertTrue(mergedWakeup.isSignedIn)
        assertTrue(mergedWakeup.isPendingDiscovery)
        assertFalse(mergedWakeup.isPlaying)
        assertEquals("", mergedWakeup.sleepTimerBadge)

        val signedOut = SoulbeetWidgetUpdater.resolveMergedSnapshot(
            existing = existing,
            incoming = WidgetPlaybackSnapshot(isSignedIn = false),
            preserveTrackIfEmpty = false,
        )
        assertFalse(signedOut.isSignedIn)
        assertEquals("", signedOut.trackId)
    }

    @Test
    fun cleartextNonPrivateUrlEnforcesStrictIpv4OctetsAndPrivateSuffixes() {
        val privateHttpUrls = listOf(
            "http://localhost:8080",
            "http://127.0.0.1:4533",
            "http://10.0.0.5:8080",
            "http://192.168.1.42:8080",
            "http://172.16.0.1:8080",
            "http://172.31.255.254:8080",
            "http://100.64.0.1:8080",
            "http://100.127.255.254:8080",
            "http://soulbeet.local",
            "http://soulbeet.lan",
            "http://soulbeet.home",
            "http://soulbeet.internal",
            "http://nas.tailnet.ts.net",
        )
        for (url in privateHttpUrls) {
            assertFalse("Expected private URL not to warn: $url", isCleartextNonPrivateUrl(url))
        }

        val publicHttpUrls = listOf(
            "http://10.evil.com",
            "http://192.168.evil.com",
            "http://127.0.0.1.evil.com",
            "http://100.1.2.3:8080",
            "http://100.128.0.1:8080",
            "http://172.15.0.1:8080",
            "http://172.32.0.1:8080",
            "http://music.example.com",
        )
        for (url in publicHttpUrls) {
            assertTrue("Expected public cleartext URL to warn: $url", isCleartextNonPrivateUrl(url))
        }
    }
}
