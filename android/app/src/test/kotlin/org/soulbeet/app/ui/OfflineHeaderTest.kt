package org.soulbeet.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.width
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppTab
import org.soulbeet.app.R
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.media.LocalizedContext
import java.io.File
import java.time.Duration
import org.soulbeet.media.R as MediaR

/** SOULBEET_SCREENSHOT_DIR saves the header in every language. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w900dp-h900dp-xhdpi")
class OfflineHeaderTest {
    @get:Rule
    val compose = createComposeRule()

    private var shown by mutableStateOf(OfflineShown.ONLINE)
    private var tab by mutableStateOf(AppTab.LIBRARY)
    private var language by mutableStateOf("en")
    private var fontScale by mutableStateOf(1f)
    private var width by mutableStateOf(390)
    private var connect by mutableStateOf(true)
    private val pressed = mutableListOf<String>()
    private lateinit var words: (Int) -> String

    private fun show() = compose.setContent {
        val context = LocalizedContext.wrap(LocalContext.current, language)
        words = context::getString
        CompositionLocalProvider(
            LocalContext provides context,
            LocalConfiguration provides context.resources.configuration,
            LocalDensity provides Density(LocalDensity.current.density, fontScale),
        ) {
            SoulbeetTheme {
                Box(Modifier.width(width.dp).background(LocalSoulbeetColors.current.canvas).testTag("header")) {
                    SoulbeetTopAppBar(
                        title = context.getString(tab.labelRes()),
                        offline = shown,
                        unreadNotifications = 3,
                        activeTransfers = 2,
                        needsAttentionTransfers = 0,
                        showConnectAction = connect && shown == OfflineShown.ONLINE,
                        isRemoteControlling = false,
                        onOpenConnect = { pressed += "connect" },
                        onOpenNotifications = { pressed += "bell" },
                        onOpenTransfers = { pressed += "transfers" },
                        onGoOnline = { pressed += "go online" },
                        onOpenSettings = { pressed += "settings" },
                    )
                }
            }
        }
    }

    private fun SemanticsNodeInteraction.bounds(): DpRect = getUnclippedBoundsInRoot()

    private fun pill() = words(MediaR.string.player_go_online).let { goOnline ->
        val circle = "${words(R.string.modal_offline_only)}. $goOnline"
        if (compose.onAllNodesWithText(goOnline).fetchSemanticsNodes().isNotEmpty()) {
            compose.onNodeWithText(goOnline)
        } else {
            compose.onNodeWithContentDescription(circle)
        }
    }

    @Test
    fun nothingMovesWhenTheModeGoesOnOrOff() {
        show()
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR")
        for (tag in listOf("en", "de", "es", "fr", "ru")) {
            for (scale in listOf(1f, 2f)) {
                for (wide in listOf(320, 360, 390, 412, 560)) {
                    language = tag
                    fontScale = scale
                    width = wide
                    val forms = mutableSetOf<String>()
                    for (page in AppTab.entries) {
                        tab = page
                        shown = OfflineShown.ONLINE
                        compose.waitForIdle()
                        val at = "$tag $scale $wide $page"
                        val title = compose.onNodeWithText(words(page.labelRes()))
                        val settings = compose.onNodeWithContentDescription(words(R.string.android_topbar_settings_cd))
                        val before = title.bounds() to settings.bounds()
                        if (dir != null && scale == 1f && page == AppTab.LIBRARY) save(dir, "header-$tag-$wide-online")

                        shown = OfflineShown.ON
                        compose.waitForIdle()
                        assertEquals(at, before, title.bounds() to settings.bounds())
                        val pill = pill().bounds()
                        val end = title.bounds().right
                        assertTrue("$at: $end and $pill", end + 8.dp <= pill.left)
                        assertEquals("$at: ends where the bell starts", (wide - 2 - 3 * 48).toFloat(), pill.right.value, 1f)
                        forms += "${pill.width}"
                        if (dir != null && page == AppTab.LIBRARY) save(dir, "header-$tag-$wide-${scale.toInt()}x-on")

                        shown = OfflineShown.GOING_ONLINE
                        compose.waitForIdle()
                        assertEquals(at, before, title.bounds() to settings.bounds())
                        if (dir != null && scale == 1f && page == AppTab.LIBRARY) save(dir, "header-$tag-$wide-going")
                    }
                    assertEquals("$tag $scale $wide: the same on every tab", 1, forms.size)
                    println("header $tag $scale $wide: $forms")
                }
            }
        }
    }

    private fun save(dir: String, name: String) {
        val image = compose.onNodeWithTag("header").captureToImage()
        val pixels = IntArray(image.width * image.height).also { image.readPixels(it) }
        val bitmap = android.graphics.Bitmap.createBitmap(
            pixels, image.width, image.height, android.graphics.Bitmap.Config.ARGB_8888,
        )
        File(dir, "android-$name.png").outputStream().use { bitmap.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }
    }

    @Test
    fun onlyTheButtonEndsTheModeAndNothingTurnsItOn() {
        width = 460
        show()
        val names = listOf(R.string.android_topbar_connect_cd, R.string.android_topbar_settings_cd)
        names.forEach { compose.onNodeWithContentDescription(words(it)).performClick() }
        compose.onNodeWithTag("header").performClick()
        assertEquals(listOf("connect", "settings"), pressed)

        pressed.clear()
        shown = OfflineShown.ON
        ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
        compose.onNodeWithText("Offline only").assertIsDisplayed()
        compose.onNodeWithText("Go online").performClick()
        assertEquals(listOf("go online"), pressed)

        shown = OfflineShown.GOING_ONLINE
        repeat(9) { compose.onNodeWithText("Go online").performClick() }
        compose.onNodeWithText("Connecting...").assertIsDisplayed()
        shown = OfflineShown.ONLINE
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Connect devices").performClick()
        assertEquals("a late tap must not open Connect", listOf("go online"), pressed)
    }

    @Test
    fun theTitleTakesTheFocusFromTheButtonThatGoes() {
        shown = OfflineShown.ON
        show()
        compose.onNodeWithText("Go online").performSemanticsAction(SemanticsActions.RequestFocus)
        compose.onNodeWithText("Go online").assertIsFocused()
        shown = OfflineShown.GOING_ONLINE
        compose.onNodeWithText("Go online").assertIsFocused()
        shown = OfflineShown.ONLINE
        compose.waitForIdle()
        compose.onNodeWithText("Library").assertIsFocused()
    }
}
