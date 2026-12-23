package org.soulbeet.app

import android.content.Context
import android.view.View
import android.view.ViewGroup
import android.widget.TextView
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.widget.WidgetPlaybackSnapshot
import org.soulbeet.app.widget.fitted
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice

/** The device on the widget. SOULBEET_SCREENSHOT_DIR saves every state. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi", application = android.app.Application::class)
class WidgetDeviceTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val song = WidgetPlaybackSnapshot(
        isSignedIn = true, trackId = "song", title = "Paper Lanterns", artist = "Static Harbor", isPlaying = true,
        deviceName = "Kitchen", devicePlatform = FfiDevicePlatform.ANDROID,
    )

    private fun View.all(): List<View> =
        listOf(this) + if (this is ViewGroup) (0 until childCount).flatMap { getChildAt(it).all() } else emptyList()

    private fun View.text(words: String) =
        all().filterIsInstance<TextView>().firstOrNull { it.visibility == View.VISIBLE && it.text.toString() == words }

    private fun View.named(name: String) = all().firstOrNull { it.contentDescription?.toString() == name }

    private fun View.place(): List<Int> {
        var (x, y) = 0 to 0
        var at: View? = this
        while (at != null) {
            x += at.left
            y += at.top
            at = at.parent as? View
        }
        return listOf(x, y, x + width, y + height)
    }

    @Test
    fun theDeviceHasItsOwnPlaceAndTheLineBelowStaysFree() {
        for (width in listOf(250, 360)) {
            val plays = drawWidget("elsewhere", song, width)
            val device = checkNotNull(plays.text("Kitchen")).place()
            val line = checkNotNull(plays.text("Static Harbor")).place()
            assertNotNull(plays.named("Playing on Kitchen"))
            assertTrue("$device ends above $line", device[3] <= line[1])
            assertTrue("beside the title", checkNotNull(plays.text("Paper Lanterns")).place()[2] <= device[0])

            val paused = drawWidget("elsewhere-paused", song.copy(isPlaying = false), width)
            assertNotNull(paused.named("Paused on Kitchen"))
            val away = drawWidget("elsewhere-away", song.copy(deviceAway = true), width)
            val trouble = drawWidget("elsewhere-failed", song.copy(notice = PlaybackNotice.Failed(PlaybackFailure.LOAD)), width)
            for ((drawn, words) in listOf(away to "Reconnecting to Kitchen…", trouble to "Couldn't load this song")) {
                assertEquals(words, line.take(2), checkNotNull(drawn.text(words)).place().take(2))
                assertEquals(words, device, checkNotNull(drawn.text("Kitchen")).place())
                assertNull(drawn.text("Static Harbor"))
            }
        }
    }

    @Test
    fun aLongNameLeavesTheTitleItsRoom() {
        val long = song.copy(deviceName = "Recording studio in the upstairs bedroom", title = "The Lights Across the Water")
        for (size in listOf(1f, 1.3f)) {
            RuntimeEnvironment.setFontScale(size)
            for (width in listOf(250, 360)) {
                val drawn = drawWidget("elsewhere-long-$size", long, width)
                val title = checkNotNull(drawn.text(long.title)).place()
                val room = (width - 78) / 2 * context.resources.displayMetrics.density
                assertTrue("$size $width: $title", title[2] - title[0] >= room - 2)
                assertNotNull(drawn.named("Playing on Recording studio in the upstairs bedroom"))
            }
        }
        assertEquals("Kitchen", fitted(context, " Kitchen ", 200, 12f))
        assertTrue(fitted(context, long.deviceName, 60, 12f).endsWith("…"))
    }
}
