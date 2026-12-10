package org.soulbeet.app

import android.graphics.Bitmap
import android.graphics.Canvas as AndroidCanvas
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Canvas as ComposeCanvas
import androidx.compose.ui.graphics.drawscope.CanvasDrawScope
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.ui.components.MixMotif
import org.soulbeet.app.ui.components.MixSleeveAnimScratch
import org.soulbeet.app.ui.components.MixSleeveLayout
import org.soulbeet.app.ui.components.MixSleeveSizeCache
import org.soulbeet.app.ui.components.ViewBoxScaleMode
import org.soulbeet.app.ui.components.buildDecadeFoilBrush
import org.soulbeet.app.ui.components.drawAnimatedMixMotif
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.isAnimationAllowed
import org.soulbeet.app.ui.components.motifViewBoxSpecFor
import org.soulbeet.app.ui.components.viewBoxMapperFor
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.media.MediaPlaybackUiState

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class MixSleeveAnimationsTest {

    @Test
    fun all34MotifsRenderAnimatedFramesWithoutThrowingInWideAndSquare() {
        assertEquals(34, MixMotif.entries.size)
        val scratch = MixSleeveAnimScratch()
        val drawScope = CanvasDrawScope()
        val timestamps = longArrayOf(0L, 150L, 4500L, 12345L)
        val layouts = listOf(
            MixSleeveLayout.WIDE to Size(400f, 200f),
            MixSleeveLayout.SQUARE to Size(200f, 200f),
            MixSleeveLayout.SQUARE to Size(88f, 88f),
        )

        for ((layout, sz) in layouts) {
            val bitmap = Bitmap.createBitmap(sz.width.toInt(), sz.height.toInt(), Bitmap.Config.ARGB_8888)
            val composeCanvas = ComposeCanvas(AndroidCanvas(bitmap))
            for (motif in MixMotif.entries) {
                val mapper = viewBoxMapperFor(motif, sz.width, sz.height, layout)
                assertTrue("Mapper scale must be positive for $motif ($layout)", mapper.s(1f) > 0f)
                val cache = MixSleeveSizeCache(motif, layout, sz.width, sz.height)
                for (ts in timestamps) {
                    drawScope.draw(
                        density = Density(2f),
                        layoutDirection = LayoutDirection.Ltr,
                        canvas = composeCanvas,
                        size = sz,
                    ) {
                        drawAnimatedMixMotif(
                            cache = cache,
                            elapsedMs = ts,
                            scratch = scratch,
                        )
                    }
                }
            }
            bitmap.recycle()
        }
    }

    @Test
    fun decadeFoilBrushProducesValidBrushesAcrossSweepAndRestPhases() {
        val decadeMotifs = listOf(MixMotif.DECADE_80S, MixMotif.DECADE_90S, MixMotif.DECADE_2000S)
        val timestamps = longArrayOf(0L, 50L, 500L, 2400L, 4800L, 5260L, 5280L, 7000L, 8499L, 8501L, 12345L)
        for (motif in decadeMotifs) {
            for (isSquare in listOf(false, true)) {
                for (ts in timestamps) {
                    val brush = buildDecadeFoilBrush(
                        motif = motif,
                        canvasW = if (isSquare) 200f else 400f,
                        canvasH = 200f,
                        textTopLeft = Offset(120f, 50f),
                        isSquare = isSquare,
                        elapsedMs = ts,
                    )
                    assertNotNull("Expected non-null foil brush for $motif at $ts", brush)
                    assertTrue(
                        "Decade foil brush for $motif at $ts must always be ShaderBrush (never SolidColor) to avoid AndroidTextPaint sticky alpha pops",
                        brush is androidx.compose.ui.graphics.ShaderBrush,
                    )
                }
            }
        }
    }

    @Test
    fun reducedMotionDisablesAnimationEvenWhenActive() {
        assertTrue(isAnimationAllowed(isActive = true, reducedMotion = false))
        assertFalse(isAnimationAllowed(isActive = true, reducedMotion = true))
        assertFalse(isAnimationAllowed(isActive = false, reducedMotion = false))
        assertFalse(isAnimationAllowed(isActive = false, reducedMotion = true))
    }

    @Test
    fun activeMixSlugMatchingHandlesPrefixesHyphensAndAliases() {
        assertTrue(isActiveMixSlug("rainy_day", "rainy_day"))
        assertTrue(isActiveMixSlug("mix.moment.RAINY_DAY", "rainy-day"))
        assertTrue(isActiveMixSlug("weekly_radar", "mix.rolling.balanced"))
        assertTrue(isActiveMixSlug("comfort", "conservative"))
        assertTrue(isActiveMixSlug("deep_cuts", "adventurous"))
        assertTrue(isActiveMixSlug("christmas", "mix.seasonal.winter_holiday"))
        assertTrue(isActiveMixSlug("nye", "new_years_eve"))
        assertTrue(isActiveMixSlug("drive_mix", "drive"))

        // Custom fallback slugs only match identically normalized slugs
        assertTrue(isActiveMixSlug("mix.custom.late-coding", "late_coding"))
        assertFalse(isActiveMixSlug("late_coding", "morning_coding"))
        assertFalse(isActiveMixSlug(null, "rainy_day"))
        assertFalse(isActiveMixSlug("rainy_day", null))
        assertFalse(isActiveMixSlug("  ", "rainy_day"))
    }

    @Test
    fun activePlayingStateRequiresActivePlaybackAndResolvesExplicitAndExternalSources() {
        val rainyMix = ContextualMixUi(
            slug = "rainy_day",
            kind = "moment",
            i18nKey = "mix.moment.rainy_day",
            title = "Rainy Day",
            subtitle = "Rainy tunes",
            countryCode = null,
            localPct = null,
            ownedPct = 80,
            offlinePriority = false,
            excludeFromCoreTaste = false,
            steering = CultureSteeringOption.BALANCED,
            activeFrom = null,
            activeUntil = null,
            expiresAt = null,
            navidromePlaylistId = "pl-rainy",
            trackCount = 20,
            targetTracks = 25,
        )
        val radarPlaylist = FfiPlaylist(
            id = "pl-radar",
            name = "Fresh Picks",
            comment = null,
            owner = "alice",
            songCount = 25L,
            durationSecs = 4500L,
            coverArtId = null,
            isSmart = true,
            kind = "discovery",
            slug = "weekly_radar",
            changedAt = null,
            offlinePriority = false,
            updatedAt = 0L,
        )

        // Paused playback must never return an active slug or playlist ID
        val pausedState = AppUiState(
            playback = MediaPlaybackUiState(
                currentTrackId = "trk-1",
                isPlaying = false,
                sourceLabel = "Rainy Day",
            ),
            playbackOrigin = PlaybackOrigin.Mix(slug = "rainy_day", playlistId = "pl-rainy"),
            contextualMixes = listOf(rainyMix),
            playlists = listOf(radarPlaylist),
        )
        assertNull(pausedState.activePlayingMixSlug)
        assertNull(pausedState.activePlayingPlaylistId)

        // Active playback with explicit tracked origin resolves cleanly
        val playingExplicit = pausedState.copy(
            playback = pausedState.playback.copy(isPlaying = true),
        )
        assertEquals("rainy_day", playingExplicit.activePlayingMixSlug)
        assertEquals("pl-rainy", playingExplicit.activePlayingPlaylistId)

        // External playback (e.g. Android Auto) without explicit ViewModel origin falls back to sourceLabel
        val externalAutoState = AppUiState(
            playback = MediaPlaybackUiState(
                currentTrackId = "trk-2",
                isPlaying = true,
                sourceLabel = "Fresh Picks",
            ),
            playbackOrigin = PlaybackOrigin.UnknownExternal,
            contextualMixes = listOf(rainyMix),
            playlists = listOf(radarPlaylist),
        )
        assertEquals("weekly_radar", externalAutoState.activePlayingMixSlug)
        assertEquals("pl-radar", externalAutoState.activePlayingPlaylistId)
    }

    @Test
    fun albumTitledLikeAMixDoesNotActivateMixSleeve() {
        val rainyMix = ContextualMixUi(
            slug = "rainy_day",
            kind = "moment",
            i18nKey = "mix.moment.rainy_day",
            title = "Rainy Day",
            subtitle = "Rainy tunes",
            countryCode = null,
            localPct = null,
            ownedPct = 80,
            offlinePriority = false,
            excludeFromCoreTaste = false,
            steering = CultureSteeringOption.BALANCED,
            activeFrom = null,
            activeUntil = null,
            expiresAt = null,
            navidromePlaylistId = "pl-rainy",
            trackCount = 20,
            targetTracks = 25,
        )
        val albumNamedRainyDay = AppUiState(
            playback = MediaPlaybackUiState(
                currentTrackId = "album-trk-1",
                isPlaying = true,
                sourceLabel = "Rainy Day",
            ),
            playbackOrigin = PlaybackOrigin.NonMix,
            contextualMixes = listOf(rainyMix),
        )
        assertNull(albumNamedRainyDay.activePlayingMixSlug)
        assertNull(albumNamedRainyDay.activePlayingPlaylistId)
    }

    @Test
    fun externalQueueChangeWithNullSourceLabelClearsExplicitMixOrigin() {
        val prevPlayback = MediaPlaybackUiState(
            currentTrackId = "mix-trk-1",
            isPlaying = true,
            sourceLabel = "Rainy Day",
            queueTrackIds = listOf("mix-trk-1", "mix-trk-2"),
        )
        val externalPlayback = MediaPlaybackUiState(
            currentTrackId = "ext-trk-9",
            isPlaying = true,
            sourceLabel = null,
            queueTrackIds = listOf("ext-trk-9"),
        )
        val (reconciledOrigin, reconciledPending) = reconcilePlaybackOrigin(
            currentOrigin = PlaybackOrigin.Mix(slug = "rainy_day", playlistId = "pl-rainy"),
            pendingDispatch = null,
            prevPlayback = prevPlayback,
            newPlayback = externalPlayback,
        )
        assertEquals(PlaybackOrigin.UnknownExternal, reconciledOrigin)
        assertNull(reconciledPending)

        val stateAfterExternalChange = AppUiState(
            playback = externalPlayback,
            playbackOrigin = reconciledOrigin,
        )
        assertNull(stateAfterExternalChange.activePlayingMixSlug)
        assertNull(stateAfterExternalChange.activePlayingPlaylistId)
    }

    @Test
    fun pendingMixContainerDispatchOnlyCommitsWhenQueueTransitions() {
        val prevOrigin = PlaybackOrigin.NonMix
        val pending = PendingOriginDispatch(
            origin = PlaybackOrigin.Mix(slug = "morning", playlistId = "pl-morning"),
            expectedSourceLabel = "Morning",
            commitOnTransitionOnly = true,
        )
        val existingPlayback = MediaPlaybackUiState(
            currentTrackId = "album-trk-1",
            isPlaying = true,
            sourceLabel = "Some Album",
            queueTrackIds = listOf("album-trk-1", "album-trk-2"),
        )

        // If container playback fails/is empty and previous audio stays active, origin remains NonMix.
        val (unchangedOrigin, stillPending) = reconcilePlaybackOrigin(
            currentOrigin = prevOrigin,
            pendingDispatch = pending,
            prevPlayback = existingPlayback,
            newPlayback = existingPlayback.copy(positionMs = 15_000L),
        )
        assertEquals(PlaybackOrigin.NonMix, unchangedOrigin)
        assertNotNull(stillPending)

        // Once the bridge actually loads the Morning mix queue, origin commits to Mix("morning").
        val mixPlayback = MediaPlaybackUiState(
            currentTrackId = "mix-trk-1",
            isPlaying = true,
            sourceLabel = "Morning",
            queueTrackIds = listOf("mix-trk-1", "mix-trk-2"),
        )
        val (committedOrigin, clearedPending) = reconcilePlaybackOrigin(
            currentOrigin = unchangedOrigin,
            pendingDispatch = stillPending,
            prevPlayback = existingPlayback,
            newPlayback = mixPlayback,
        )
        assertEquals(PlaybackOrigin.Mix(slug = "morning", playlistId = "pl-morning"), committedOrigin)
        assertNull(clearedPending)
    }

    @Test
    fun decadeRestBrushIsReusedWhenIdleAndWideViewBoxSpecsMatchWeb() {
        for (motif in listOf(MixMotif.DECADE_80S, MixMotif.DECADE_90S, MixMotif.DECADE_2000S)) {
            val cache = MixSleeveSizeCache(motif, MixSleeveLayout.WIDE, 400f, 200f)
            val rest = cache.decadeRestBrush
            assertNotNull("Expected cached resting brush for $motif", rest)

            val atZero = buildDecadeFoilBrush(
                motif = motif,
                canvasW = 400f,
                canvasH = 200f,
                textTopLeft = Offset(120f, 50f),
                isSquare = false,
                elapsedMs = 0L,
                restBrush = rest,
            )
            val atRestPhase = buildDecadeFoilBrush(
                motif = motif,
                canvasW = 400f,
                canvasH = 200f,
                textTopLeft = Offset(120f, 50f),
                isSquare = false,
                elapsedMs = 7000L,
                restBrush = rest,
            )
            val atActiveSweep = buildDecadeFoilBrush(
                motif = motif,
                canvasW = 400f,
                canvasH = 200f,
                textTopLeft = Offset(120f, 50f),
                isSquare = false,
                elapsedMs = 2400L,
                restBrush = rest,
            )

            assertSame("Idle t=0 should reuse cached resting brush", rest, atZero)
            assertSame("Idle rest phase should reuse cached resting brush", rest, atRestPhase)
            assertNotSame("Active sweep should build moving foil brush", rest, atActiveSweep)
        }

        // Storm Night Wide uses MEET to prevent top bolt clipping.
        val stormSpec = motifViewBoxSpecFor(MixMotif.STORM_NIGHT)
        assertEquals(ViewBoxScaleMode.MEET, stormSpec.scaleMode)

        // Fresh Arrivals + Rolling Wide sleeves center on vbY = -18, vbH = 212.
        for (motif in listOf(
            MixMotif.FRESH_ARRIVALS,
            MixMotif.ROLLING_COMFORT,
            MixMotif.ROLLING_RADAR,
            MixMotif.ROLLING_DEEP_CUTS,
        )) {
            val spec = motifViewBoxSpecFor(motif)
            assertEquals(-18f, spec.viewY, 0.001f)
            assertEquals(212f, spec.height, 0.001f)
            val mapper = viewBoxMapperFor(motif, 400f, 200f, MixSleeveLayout.WIDE)
            assertEquals(-18f, mapper.viewY, 0.001f)
            assertEquals(212f, mapper.viewH, 0.001f)
        }
    }
}
