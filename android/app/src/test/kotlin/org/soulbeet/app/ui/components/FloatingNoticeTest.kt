package org.soulbeet.app.ui.components

import android.app.Application
import android.content.res.Configuration
import android.content.res.Resources
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.inspector.WindowInspector
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.NoticeAction
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import java.io.File
import java.util.Locale

/** SOULBEET_SCREENSHOT_DIR saves the notice in every language. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi", application = Application::class)
class FloatingNoticeTest {
    @get:Rule val compose = createComposeRule()

    private val notice = mutableStateOf<UiNotice?>(null)
    private var pressed = 0

    private fun show() = compose.setContent {
        SoulbeetTheme {
            Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas))
            FloatingNotice(notice.value) { notice.value = null }
        }
    }

    private fun words(language: String): Resources {
        val app = RuntimeEnvironment.getApplication()
        val spoken = Configuration(app.resources.configuration).apply { setLocale(Locale.forLanguageTag(language)) }
        return app.createConfigurationContext(spoken).resources
    }

    private fun shoot(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        val view = WindowInspector.getGlobalWindowViews().last()
        val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        compose.runOnUiThread { view.draw(Canvas(bitmap)) }
        File(dir).mkdirs()
        File(dir, "$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun lines(text: SemanticsNodeInteraction): TextLayoutResult {
        val layouts = mutableListOf<TextLayoutResult>()
        text.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        return layouts.single()
    }

    private fun isWhole(text: SemanticsNodeInteraction, what: String) {
        val lines = lines(text)
        assertFalse(what, lines.didOverflowHeight || lines.isLineEllipsized(lines.lineCount - 1))
        text.assertIsDisplayed()
        assertEquals(what, text.getUnclippedBoundsInRoot(), text.getBoundsInRoot())
    }

    private fun tellsThatSongsCouldNotStart(name: String) {
        show()
        for (language in listOf("en", "de", "fr", "es", "ru")) {
            for (count in listOf(1, 12)) {
                val words = words(language)
                val line = words.getQuantityString(R.plurals.playlists_review_toast_refused, count, count, "Night Garden Radio")
                val open = words.getQuantityString(R.plurals.playlists_review_open_refused, count)
                compose.runOnIdle { notice.value = UiNotice(line, action = NoticeAction(open) { pressed++ }) }
                compose.waitForIdle()
                val text = compose.onNodeWithText(line)
                val button = compose.onNodeWithText(open, useUnmergedTree = true)
                isWhole(text, line)
                isWhole(button, open)
                val (said, press) = text.getUnclippedBoundsInRoot() to button.getUnclippedBoundsInRoot()
                assertTrue("$said $press", press.top >= said.bottom || press.left >= said.right && lines(text).lineCount == 1)
                shoot("$name-$language-$count")
                button.performClick()
                compose.runOnIdle { notice.value = UiNotice(line) }
                compose.waitForIdle()
                isWhole(compose.onNodeWithText(line), line)
            }
        }
        assertEquals(10, pressed)
    }

    @Test
    fun aRefusedSongIsToldWhole() = tellsThatSongsCouldNotStart("android-notice-390")

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aRefusedSongIsToldWholeOnASmallPhone() = tellsThatSongsCouldNotStart("android-notice-320")

    @Test @Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi", fontScale = 2f)
    fun aRefusedSongIsToldWholeInLargeText() = tellsThatSongsCouldNotStart("android-notice-390-large-text")

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun aRefusedSongIsToldWholeInLargeTextOnASmallPhone() = tellsThatSongsCouldNotStart("android-notice-320-large-text")

    @Test @Config(sdk = [34], qualifiers = "en-w844dp-h390dp-land-xhdpi", fontScale = 2f)
    fun aRefusedSongIsToldWholeInLargeTextOnATurnedPhone() = tellsThatSongsCouldNotStart("android-notice-844-large-text")

    @Test
    fun aShortNoticeKeepsItsButtonOnItsLine() {
        show()
        compose.runOnIdle { notice.value = UiNotice("Song removed", action = NoticeAction("Undo") {}) }
        val said = compose.onNodeWithText("Song removed").getUnclippedBoundsInRoot()
        val press = compose.onNodeWithText("Undo", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue("$said $press", press.left >= said.right)
        assertEquals(((said.top + said.bottom) / 2).value, ((press.top + press.bottom) / 2).value, 1f)
    }
}
