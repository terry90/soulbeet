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

    /** The words of the line, which a small widget may cut. */
    private fun View.line(name: String) =
        checkNotNull(named(name)) { name }.all().filterIsInstance<TextView>().single()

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
    fun theLineOfTheArtistSaysWhereTheSongPlays() {
        val here = song.copy(deviceName = "", sleepTimerBadge = "20m")
        for (width in listOf(250, 360)) {
            val before = drawWidget("here", here, width)
            val title = checkNotNull(before.text("Paper Lanterns")).place()
            val line = checkNotNull(before.text("Static Harbor")).place()
            val there = here.copy(deviceName = "Kitchen")
            val states = mapOf(
                "Playing on Kitchen" to drawWidget("elsewhere", there, width),
                "Paused on Kitchen" to drawWidget("elsewhere-paused", there.copy(isPlaying = false), width),
                "Reconnecting to Kitchen…" to drawWidget("elsewhere-away", there.copy(deviceAway = true), width),
            )
            val words = states.map { (words, drawn) ->
                assertEquals(words, title, checkNotNull(drawn.text("Paper Lanterns")).place())
                assertNotNull("the sleep timer stays", drawn.text("20m"))
                assertNull(drawn.text("Static Harbor"))
                assertEquals("$width $words", 0, drawn.line(words).layout.getEllipsisCount(0))
                drawn.line(words).place()
            }
            assertEquals("the words stand still", 1, words.map { it.take(2) }.distinct().size)
            assertEquals("in the line of the artist", listOf(line[1], line[3]), listOf(words[0][1], words[0][3]))
            assertNotNull(states.getValue("Playing on Kitchen").text("Playing on Kitchen"))

            val trouble = drawWidget("elsewhere-failed", there.copy(notice = PlaybackNotice.Failed(PlaybackFailure.LOAD)), width)
            assertEquals(line.take(2), checkNotNull(trouble.text("Couldn't load this song")).place().take(2))
            assertNull(trouble.named("Playing on Kitchen"))
            val nothing = there.copy(trackId = "", title = "", artist = "", isPlaying = false)
            val drawn = drawWidget("elsewhere-nothing", nothing, width)
            val silent = drawn.line("Nothing playing on Kitchen")
            assertTrue("$width ${silent.text}", silent.text.startsWith("Nothing playing on K"))
            assertNull("nothing can play there", drawn.named(context.getString(R.string.android_player_play_cd)))
            assertNull(drawn.named(context.getString(R.string.android_player_next_cd)))
        }
    }

    @Test
    fun withoutASongThisPhoneGoesOnWithItsQueueAndHasNoNextOne() {
        val play = context.getString(R.string.android_player_play_cd)
        val next = context.getString(R.string.android_player_next_cd)
        val paused = song.copy(deviceName = "", isPlaying = false)
        val before = drawWidget("here-paused", paused, 250)
        val ready = drawWidget("here-nothing", paused.copy(trackId = "", title = "", artist = ""), 250)
        assertNotNull(before.named(next))
        assertNull(ready.named(next))
        assertEquals("Play stays in its place", before.named(play)?.place(), checkNotNull(ready.named(play)).place())
    }

    @Test
    fun aLongNameIsCutBeforeItsNumber() {
        val long = song.copy(deviceName = "Samsung Internet on Android (2)", title = "The Lights Across the Water")
        for (size in listOf(1f, 1.3f)) {
            RuntimeEnvironment.setFontScale(size)
            for (width in listOf(250, 360)) {
                val drawn = drawWidget("elsewhere-long-$size", long, width)
                val words = drawn.line("Playing on Samsung Internet on Android (2)")
                assertTrue("$size $width: ${words.text}", Regex("Playing on Sa.*… \\(2\\)").matches(words.text))
                assertEquals(0, words.layout.getEllipsisCount(0))
            }
        }
        assertEquals("Samsung Internet on… (2)", shortName(" Samsung Internet on Android (2) "))
    }
}
