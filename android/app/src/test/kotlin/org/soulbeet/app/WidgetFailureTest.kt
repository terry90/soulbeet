package org.soulbeet.app

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.TextView
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathMeasure
import androidx.compose.ui.graphics.PathOperation
import androidx.compose.ui.graphics.vector.PathParser
import androidx.compose.ui.graphics.vector.VectorPath
import androidx.compose.ui.graphics.vector.toPath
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
import org.robolectric.RobolectricTestRunner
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

/** The real widget, drawn from its remote views. SOULBEET_SCREENSHOT_DIR saves each. */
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

    @OptIn(ExperimentalGlanceRemoteViewsApi::class)
    private fun draw(name: String, notice: PlaybackNotice?, widthDp: Int): View = runBlocking {
        val snapshot = song.copy(notice = notice, isPlaying = notice == null)
        val views = GlanceRemoteViews().compose(context, DpSize(widthDp.dp, 110.dp)) {
            SoulbeetWidgetContent(context, snapshot, widthDp)
        }.remoteViews
        val host = FrameLayout(context)
        val view = views.apply(context, host)
        host.addView(view)
        val width = (widthDp * density).roundToInt()
        val height = (110 * density).roundToInt()
        host.measure(
            View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY),
        )
        host.layout(0, 0, width, height)
        System.getenv("SOULBEET_SCREENSHOT_DIR")?.let { dir ->
            val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            host.draw(Canvas(bitmap))
            File(dir).mkdirs()
            File(dir, "widget-$name-$widthDp.png").outputStream().use {
                check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it))
            }
        }
        host
    }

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
        assertNotNull(draw("no-server", PlaybackNotice.Failed(PlaybackFailure.NO_SERVER), 250).named("Open Settings"))
        assertNotNull(draw("missing", PlaybackNotice.Failed(PlaybackFailure.MISSING), 250).named("Play"))
    }

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun aNarrowMiddleKeepsTheCircle() {
        assertNull(draw("ru-failed", load, 250).text("Повторить"))
        assertNotNull(draw("ru-failed", load, 360).text("Повторить"))
    }

    @Test
    fun theWidgetIsDrawnAgainForItsNewSize() {
        assertEquals(SizeMode.Exact, SoulbeetGlanceWidget().sizeMode)
    }

    @Test
    fun theGearIsTheOneOfTheApp() {
        val app = Icons.Outlined.Settings.root.filterIsInstance<VectorPath>().single().pathData.toPath()
        val xml = context.resources.getXml(R.drawable.ic_widget_settings)
        while (xml.name != "path") xml.next()
        val data = xml.getAttributeValue("http://schemas.android.com/apk/res/android", "pathData")
        val widget = PathParser().parsePathString(data).toPath()
        val difference = Path.combine(PathOperation.Xor, app, widget)
        val measured = PathMeasure().apply { setPath(difference, false) }
        assertEquals(app.getBounds(), widget.getBounds())
        assertTrue("${measured.length}", measured.length < 0.5f)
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
