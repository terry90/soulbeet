package org.soulbeet.app

import android.content.Context
import android.view.View
import android.view.ViewGroup
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import kotlin.math.roundToInt
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.app.widget.WidgetPlaybackSnapshot
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.MediaPlaybackUiState

/** The buttons of the widget for a new song and for one of the library. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi", application = android.app.Application::class)
class WidgetDecisionTest {
    private val density = ApplicationProvider.getApplicationContext<Context>().resources.displayMetrics.density
    private val pick = WidgetPlaybackSnapshot(
        isSignedIn = true, trackId = "song", title = "Paper Lanterns", artist = "Static Harbor", isPlaying = true,
        isPendingDiscovery = true,
    )

    private fun View.all(): List<View> =
        listOf(this) + if (this is ViewGroup) (0 until childCount).flatMap { getChildAt(it).all() } else emptyList()

    private fun View.named(name: String) = all().firstOrNull { it.contentDescription?.toString() == name }

    /** Left and right in dp. */
    private fun View.sides(): Pair<Int, Int> {
        var x = 0
        var at: View? = this
        while (at != null) {
            x += at.left
            at = at.parent as? View
        }
        return (x / density).roundToInt() to ((x + width) / density).roundToInt()
    }

    @Test
    fun dropStandsLeftOfKeepOnlyWithTheSettingForIt() {
        for (width in listOf(250, 360)) {
            val keepOnly = drawWidget("waiting", pick, width)
            assertNull(keepOnly.named("Drop"))
            assertNotNull(keepOnly.named("Keep"))

            val both = drawWidget("waiting-drop", pick.copy(offersDrop = true), width)
            val drop = checkNotNull(both.named("Drop")).sides()
            val keep = checkNotNull(both.named("Keep")).sides()
            assertTrue("$width: $drop $keep", drop.second < keep.first)
            assertEquals("icons of 18 in circles of 38, 8 apart", 46, keep.first - drop.first)
            val play = checkNotNull(both.named("Pause")).sides()
            assertTrue("$width: $keep $play", keep.second < play.first)
            assertEquals(
                "Next stays where it is",
                keepOnly.named("Next track")?.sides(),
                both.named("Next track")?.sides(),
            )
        }
    }

    @Test
    fun aSongOfTheLibraryHasItsHeartWithEitherSetting() {
        for (offersDrop in listOf(false, true)) {
            val own = drawWidget("own", pick.copy(isPendingDiscovery = false, offersDrop = offersDrop), 250)
            assertNull(own.named("Drop"))
            assertNull(own.named("Keep"))
            assertNotNull(own.named("Favorite"))
        }
    }

    @Test
    fun theHeartOfASeasonalSongIsNamedAfterWhatItDoesAndKeepsItsPlace() {
        val own = pick.copy(isPendingDiscovery = false)
        val name = "Add to favorites and library"
        val heart = checkNotNull(drawWidget("own", own, 250).named("Favorite"))
        val seasonal = checkNotNull(drawWidget("seasonal", own.copy(isSeasonal = true), 250).named(name))
        assertEquals(heart.sides(), seasonal.sides())
        assertNull(drawWidget("seasonal-starred", own.copy(isSeasonal = true, isStarred = true), 250).named(name))

        val state = MediaPlaybackUiState(currentTrackId = "song", isSeasonal = true)
        assertTrue(SoulbeetWidgetUpdater.mapPlaybackState(state, isSignedIn = true).isSeasonal)
    }

    @Test
    fun aPressOnDropCountsOnceTheWidgetHasShownItForAMoment() {
        val waiting = pick.copy(offersDrop = true)
        drawWidget("before-drop", waiting.copy(trackId = "before", isPendingDiscovery = false), 250)
        ShadowSystemClock.advanceBy(Duration.ofMinutes(4))
        drawWidget("waiting-drop", waiting, 250)
        assertFalse("the heart stood there", SoulbeetWidgetUpdater.takesDrop())
        ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
        assertTrue(SoulbeetWidgetUpdater.takesDrop())
        drawWidget("waiting-drop", waiting.copy(isPlaying = false), 250)
        assertTrue("it is the same Drop", SoulbeetWidgetUpdater.takesDrop())
    }

    @Test
    fun theSettingComesWithThePlayer() {
        fun snapshot(action: LibrarySecondaryAction) = SoulbeetWidgetUpdater.mapPlaybackState(
            MediaPlaybackUiState(currentTrackId = "song", isPendingDiscovery = true, librarySecondaryAction = action),
            isSignedIn = true,
        )
        assertTrue(snapshot(LibrarySecondaryAction.DISLIKE_SKIP).offersDrop)
        assertFalse(snapshot(LibrarySecondaryAction.START_RADIO).offersDrop)
    }
}
