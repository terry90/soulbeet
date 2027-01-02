package org.soulbeet.app

import android.app.Activity
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.HardwareRenderer
import android.graphics.PixelFormat
import android.graphics.RenderNode
import android.media.ImageReader
import android.os.Build
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.TextView
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.glance.appwidget.ExperimentalGlanceRemoteViewsApi
import androidx.glance.appwidget.GlanceRemoteViews
import androidx.glance.appwidget.SizeMode
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.widget.SoulbeetGlanceWidget
import org.soulbeet.app.widget.SoulbeetWidgetContent
import org.soulbeet.app.widget.SoulbeetWidgetPrefs
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.app.widget.WidgetPlaybackSnapshot
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice
import java.io.File
import kotlin.math.roundToInt

/** The real widget, drawn from its remote views, 110 dp high. SOULBEET_SCREENSHOT_DIR saves it. */
@OptIn(ExperimentalGlanceRemoteViewsApi::class)
internal fun drawWidget(name: String, snapshot: WidgetPlaybackSnapshot, widthDp: Int): View = runBlocking {
    val context = ApplicationProvider.getApplicationContext<Context>()
    val density = context.resources.displayMetrics.density
    val views = GlanceRemoteViews().compose(context, DpSize(widthDp.dp, 110.dp)) {
        SoulbeetWidgetContent(context, snapshot, widthDp)
    }.remoteViews
    val host = FrameLayout(context)
    host.addView(views.apply(context, host))
    val width = (widthDp * density).roundToInt()
    val height = (110 * density).roundToInt()
    host.measure(
        View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
        View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY),
    )
    host.layout(0, 0, width, height)
    System.getenv("SOULBEET_SCREENSHOT_DIR")?.let { dir ->
        File(dir).mkdirs()
        File(dir, "widget-$name-$widthDp.png").outputStream().use {
            check(host.picture().compress(Bitmap.CompressFormat.PNG, 100, it))
        }
    }
    host
}

/** From Android 12 on the corners are cut by the hardware, and a plain canvas would leave them square. */
internal fun View.picture(): Bitmap {
    val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return bitmap.also { draw(Canvas(it)) }
    (parent as? ViewGroup)?.removeView(this)
    Robolectric.buildActivity(Activity::class.java).setup().get()
        .setContentView(this, ViewGroup.LayoutParams(width, height))
    shadowOf(Looper.getMainLooper()).idle()
    check(isHardwareAccelerated)
    ImageReader.newInstance(width, height, PixelFormat.RGBA_8888, 1).use { reader ->
        val node = RenderNode("widget")
        node.setPosition(0, 0, width, height)
        draw(node.beginRecording())
        node.endRecording()
        val renderer = HardwareRenderer()
        renderer.isOpaque = false
        renderer.setSurface(reader.surface)
        renderer.setContentRoot(node)
        renderer.createRenderRequest().syncAndDraw()
        reader.acquireNextImage().use { bitmap.copyPixelsFromBuffer(it.planes[0].buffer) }
        renderer.destroy()
    }
    return bitmap
}

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi", application = android.app.Application::class)
class WidgetFailureTest {
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val density = context.resources.displayMetrics.density
    private val song = WidgetPlaybackSnapshot(
        isSignedIn = true, trackId = "song", title = "Night Drive", artist = "Avery Lane", isPlaying = true,
    )
    private val load = PlaybackNotice.Failed(PlaybackFailure.LOAD)

    private fun draw(
        name: String,
        notice: PlaybackNotice?,
        widthDp: Int,
        song: WidgetPlaybackSnapshot = this.song,
    ): View = drawWidget(name, song.copy(notice = notice, isPlaying = notice == null), widthDp)

    private fun View.all(): List<View> =
        listOf(this) + if (this is ViewGroup) (0 until childCount).flatMap { getChildAt(it).all() } else emptyList()

    private fun View.shown() = all().filter { it.isShown || it.visibility == View.VISIBLE }
    private fun View.text(words: String) = shown().filterIsInstance<TextView>().firstOrNull { it.text.toString() == words }
    private fun View.named(name: String) = shown().firstOrNull { it.contentDescription?.toString() == name }

    /** Left, top, right, bottom in dp. */
    private fun View.place(): List<Int> {
        var (x, y) = 0 to 0
        var at: View? = this
        while (at != null) {
            x += at.left
            y += at.top
            at = at.parent as? View
        }
        return listOf(x, y, x + width, y + height).map { (it / density).roundToInt() }
    }

    @Test
    fun theMessageTakesTheArtistLineAndRetryGrowsIntoTheMiddle() {
        for (width in listOf(250, 360)) {
            val before = draw("playing", null, width)
            val after = draw("failed", load, width)
            assertNull(after.text("Avery Lane"))
            val message = checkNotNull(after.text("Couldn't load this song"))
            assertEquals(checkNotNull(before.text("Avery Lane")).place().take(2), message.place().take(2))
            assertEquals(before.text("Night Drive")?.place(), after.text("Night Drive")?.place())
            assertEquals(before.named("Next track")?.place(), after.named("Next track")?.place())
            assertNotNull(after.named("Retry Night Drive"))
            val word = checkNotNull(after.text("Retry"))
            val next = checkNotNull(after.named("Next track")).place()
            assertTrue("$width: ${word.place()} $next", word.place()[2] <= next[0] - 28)
        }
    }

    @Test
    fun everyCauseOffersWhatHelps() {
        assertNotNull(draw("trying", PlaybackNotice.Trying, 250).named("Pause"))
        val retrying = draw("retrying", PlaybackNotice.Retrying, 250)
        assertNotNull("the pill keeps its size", retrying.text("Retry"))
        assertNotNull("a press pauses", retrying.named("Pause"))
        val offlineOnly = draw("offline-only", PlaybackNotice.Failed(PlaybackFailure.OFFLINE_ONLY), 250)
        assertNotNull(offlineOnly.named("Go online"))
        assertNull(offlineOnly.text("Retry"))
        assertNotNull(draw("no-server", PlaybackNotice.Failed(PlaybackFailure.NO_SERVER), 250).named("Retry Night Drive"))
        assertNotNull(draw("missing", PlaybackNotice.Failed(PlaybackFailure.MISSING), 250).named("Play"))
    }

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun aNarrowMiddleKeepsTheCircle() {
        assertNull(draw("ru-failed", load, 250).text("Повторить"))
        assertNotNull(draw("ru-failed", load, 360).text("Повторить"))
    }

    @Test
    @Config(qualifiers = "fr-w390dp-h844dp-xhdpi")
    fun theFrenchSignInHintFitsTheSmallestWidget() {
        for (scale in listOf(1f, 1.3f)) {
            RuntimeEnvironment.setFontScale(scale)
            val widget = drawWidget("fr-signed-out-$scale", WidgetPlaybackSnapshot(), 250)
            for (id in listOf(R.string.android_widget_sign_in_title, R.string.android_widget_sign_in_sub)) {
                val words = context.getString(id)
                val label = checkNotNull(widget.text(words))
                assertEquals("$scale: $words", 0, label.layout.getEllipsisCount(0))
            }
        }
    }

    /** The line in place of the artist, whole in the narrowest widget. */
    private fun saysNotReached(line: String, spoken: String) {
        val shown = drawWidget("not-reached-${spoken.hashCode()}", song.copy(deviceName = "Living room", notReached = true), 250)
        val words = checkNotNull(shown.text(line))
        assertEquals(0, words.layout.getEllipsisCount(0))
        assertEquals(spoken, words.contentDescription.toString())
        assertNull(shown.text("Avery Lane"))
        assertNotNull(shown.text("Night Drive"))
    }

    @Test
    fun aPressThatDidNotArriveIsSaidInPlaceOfTheArtist() =
        saysNotReached("Couldn’t reach the device", "Couldn’t reach Living room. Nothing was changed.")

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun theSameInGerman() =
        saysNotReached("Gerät nicht erreichbar", "Living room ist nicht erreichbar. Nichts geändert.")

    @Test
    @Config(qualifiers = "es-w390dp-h844dp-xhdpi")
    fun theSameInSpanish() =
        saysNotReached("El dispositivo no responde", "Living room no responde. No se cambió nada.")

    @Test
    @Config(qualifiers = "fr-w390dp-h844dp-xhdpi")
    fun theSameInFrench() =
        saysNotReached("Appareil injoignable", "Impossible de joindre Living room. Rien n’a changé.")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun theSameInRussian() =
        saysNotReached("Устройство недоступно", "Living room не отвечает. Ничего не изменено.")

    @Test
    fun theWidgetIsDrawnAgainForItsNewSize() {
        assertEquals(SizeMode.Exact, SoulbeetGlanceWidget().sizeMode)
    }

    @Test
    fun theHeartKeepsItsNameForScreenReadersAndMovesNothing() {
        val hearted = song.copy(isStarred = true)
        for ((state, name) in listOf(song to "Favorite", hearted to "Favorited")) {
            assertNotNull(draw("heart-${state.isStarred}", null, 250, state).named(name))
        }
        val before = checkNotNull(draw("heart-false", null, 250).named("Next track")).place()
        assertEquals(before, checkNotNull(draw("heart-true", null, 250, hearted).named("Next track")).place())
    }

    @Test
    fun aWidgetWithoutItsAppForgetsTheFailure() {
        val failed = SoulbeetWidgetUpdater.mapPlaybackState(
            MediaPlaybackUiState(currentTrackId = "song", notice = load), isSignedIn = true,
        )
        assertEquals(load, failed.notice)
        val asleep = SoulbeetWidgetUpdater.resolveMergedSnapshot(
            failed, WidgetPlaybackSnapshot(isSignedIn = true), preserveTrackIfEmpty = true,
        )
        assertEquals("song", asleep.trackId)
        assertNull(asleep.notice)
        val keys = (PlaybackFailure.entries.map(PlaybackNotice::Failed) + PlaybackNotice.Trying + PlaybackNotice.Retrying)
            .map(SoulbeetWidgetPrefs::noticeKey)
        assertEquals("each is kept apart", keys.size, keys.toSet().size)
    }
}
