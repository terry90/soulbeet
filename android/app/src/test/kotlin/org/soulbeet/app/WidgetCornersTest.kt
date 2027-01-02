package org.soulbeet.app

import android.app.Application
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Build
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.TextView
import androidx.test.core.app.ApplicationProvider
import kotlin.math.abs
import kotlin.math.roundToInt
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.widget.WidgetPlaybackSnapshot
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.R as MediaR

/** Before Android 12 a corner radius does nothing, so the pictures themselves have to be round. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [30, 34], qualifiers = "en-w390dp-h844dp-xhdpi", application = Application::class)
class WidgetCornersTest {
    @get:Rule val folder = TemporaryFolder()
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val density = context.resources.displayMetrics.density
    private val song = WidgetPlaybackSnapshot(
        isSignedIn = true, trackId = "song", title = "Paper Lanterns", artist = "Static Harbor", isPlaying = true,
    )
    private val failed = song.copy(isPlaying = false, notice = PlaybackNotice.Failed(PlaybackFailure.LOAD))
    private val surface = Color.rgb(0x1C, 0x0D, 0x2E)
    private val dark = Color.rgb(0x26, 0x13, 0x3D)
    private val green = Color.rgb(0x00, 0xE5, 0x8D)

    private fun Int.dp() = (this * density).roundToInt()

    /** [color] seen through at [alpha], on the widget. */
    private fun faded(color: Int, alpha: Float): Int {
        fun mix(part: (Int) -> Int) = (part(color) * alpha + part(surface) * (1 - alpha)).roundToInt()
        return Color.rgb(mix(Color::red), mix(Color::green), mix(Color::blue))
    }

    private fun View.all(): List<View> =
        listOf(this) + if (this is ViewGroup) (0 until childCount).flatMap { getChildAt(it).all() } else emptyList()

    private inner class Drawn(name: String, snapshot: WidgetPlaybackSnapshot, width: Int = 250) {
        private val host = drawWidget("$name-sdk${Build.VERSION.SDK_INT}", snapshot, width) as ViewGroup
        private val views = host.all().filter { it.visibility == View.VISIBLE }
            .associateWith { Rect(0, 0, it.width, it.height).apply { host.offsetDescendantRectToMyCoords(it, this) } }
        private val picture = host.picture()
        val whole = Rect(0, 0, picture.width, picture.height)

        fun named(name: String) = views.entries.first { it.key.contentDescription?.toString() == name }.value
        /** Where a press lights up in the shape of a circle or a pill. */
        val pressed = views.filterKeys { view ->
            val mask = ((view as? ImageView)?.drawable as? RippleDrawable)?.findDrawableByLayerId(android.R.id.mask)
            mask is GradientDrawable && mask.cornerRadius >= 19.dp()
        }.values

        fun text(words: String) =
            views.entries.first { (view) -> view is TextView && view.text.toString() == words }.value

        private fun says(what: String, x: Int, y: Int, expected: Int) {
            val color = picture.getPixel(x, y)
            val off = listOf<(Int) -> Int>(Color::alpha, Color::red, Color::green, Color::blue)
                .maxOf { abs(it(color) - it(expected)) }
            assertTrue("$what at $x, $y is #%08X and not #%08X".format(color, expected), off <= 2)
        }

        /** It reaches all four sides of [box], and each corner shows what lies [behind]. */
        fun isRound(what: String, box: Rect, fill: Int, behind: Int = surface) {
            val (right, bottom) = box.right - 1 to box.bottom - 1
            for ((x, y) in listOf(box.left to box.top, right to box.top, box.left to bottom, right to bottom)) {
                says("$what, its corner", x, y, behind)
            }
            for (x in listOf(box.left + 1, right - 1)) says("$what, its side", x, box.centerY(), fill)
            for (y in listOf(box.top + 1, bottom - 1)) says("$what, its edge", box.centerX(), y, fill)
        }
    }

    /** The round button with this icon in its middle. */
    private fun Rect.button() = Rect(this).apply {
        val reach = 19.dp()
        set(centerX() - reach, centerY() - reach, centerX() + reach, centerY() + reach)
    }

    private fun Rect.grown(x: Int, y: Int) = Rect(this).apply { inset(-x.dp(), -y.dp()) }

    @Test
    fun playPauseAndNextAreRound() {
        for (width in listOf(250, 360)) {
            val playing = Drawn("round-pause", song, width)
            playing.isRound("Pause", playing.named("Pause").button(), green)
            playing.isRound("Next", playing.named("Next track").button(), dark)
            val paused = Drawn("round-play", song.copy(isPlaying = false), width)
            paused.isRound("Play", paused.named("Play").button(), green)
        }
    }

    @Test
    fun aPressOnPlayAndNextIsShownRound() {
        val states = mapOf(
            "Pause" to song, "Play" to song.copy(isPlaying = false), "Retry Paper Lanterns" to failed,
            "Go online" to song.copy(isPlaying = false, notice = PlaybackNotice.Failed(PlaybackFailure.OFFLINE_ONLY)),
        )
        for ((name, state) in states) {
            val drawn = Drawn("round-press", state)
            for (button in listOf(name, "Next track")) {
                val (x, y) = drawn.named(button).run { centerX() to centerY() }
                assertTrue("$button in $name", drawn.pressed.any { it.contains(x, y) && it.height() == 38.dp() })
            }
        }
    }

    @Test
    fun playThatIsOffIsRoundAndAsFadedAsBefore() {
        val off = Drawn("round-off", song.copy(isPlaying = false, notice = PlaybackNotice.Failed(PlaybackFailure.MISSING)))
        off.isRound("Play", off.named("Play").button(), faded(green, 0.5f))
    }

    @Test
    fun retryIsRoundAroundItsWord() {
        for (width in listOf(250, 360)) {
            val drawn = Drawn("round-retry", failed, width)
            val icon = drawn.named("Retry Paper Lanterns")
            val pill = icon.button().apply { left = icon.left - 12.dp(); right = drawn.text("Retry").right + 12.dp() }
            drawn.isRound("Retry", pill, green)
        }
    }

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun retryWithoutRoomForItsWordIsACircle() {
        val drawn = Drawn("round-retry-ru", failed)
        val icon = drawn.named(context.getString(MediaR.string.player_retry_song, song.title))
        drawn.isRound("Retry", icon.button(), green)
    }

    @Test
    fun whatIsDecidedAboutASongIsRound() {
        val keep = faded(Color.rgb(0x00, 0xFF, 0x9D), 0x1F / 255f)
        fun Drawn.pill(word: String) = named(word).button().apply {
            left = named(word).left - 10.dp()
            right = text(word).right + 10.dp()
        }
        for (width in listOf(250, 360)) {
            val own = Drawn("round-favorite", song, width)
            own.isRound("Favorite", own.pill("Favorite"), dark)
            val pick = Drawn("round-keep", song.copy(isPendingDiscovery = true), width)
            pick.isRound("Keep", pick.pill("Keep"), keep)
            val both = Drawn("round-drop", song.copy(isPendingDiscovery = true, offersDrop = true), width)
            both.isRound("Drop", both.named("Drop").button(), dark)
            both.isRound("Keep", both.named("Keep").button(), keep)
        }
    }

    @Test
    fun theSleepTimerIsRound() {
        val drawn = Drawn("round-timer", song.copy(sleepTimerBadge = "20m"))
        drawn.isRound("The timer", drawn.text("20m").grown(6, 2), Color.rgb(0x3A, 0x12, 0x4C))
    }

    @Test
    fun theCoverIsRoundAndShowsItsMiddle() {
        val empty = Drawn("round-no-cover", song)
        empty.isRound("The place of the cover", empty.named("Soulbeet").grown(6, 6), dark)

        val cover = Bitmap.createBitmap(300, 200, Bitmap.Config.ARGB_8888)
        cover.eraseColor(Color.BLUE)
        Canvas(cover).drawRect(50f, 0f, 250f, 200f, Paint().apply { color = Color.RED })
        val file = folder.newFile("cover.png")
        file.outputStream().use { cover.compress(Bitmap.CompressFormat.PNG, 100, it) }
        val drawn = Drawn("round-cover", song.copy(coverArtPath = file.path))
        drawn.isRound("The cover", drawn.named("Paper Lanterns"), Color.RED)
    }

    @Test
    fun theWidgetItselfIsRound() {
        for (width in listOf(250, 360)) {
            Drawn("round-pause", song, width).run { isRound("The widget", whole, surface, behind = Color.TRANSPARENT) }
            Drawn("round-signed-out", WidgetPlaybackSnapshot(), width).run {
                isRound("The widget", whole, surface, behind = Color.TRANSPARENT)
                isRound("The sign of the app", named("Soulbeet").grown(6, 6), dark)
            }
        }
    }
}
