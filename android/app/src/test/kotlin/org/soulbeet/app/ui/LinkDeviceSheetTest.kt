package org.soulbeet.app.ui

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.inspector.WindowInspector
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import com.google.zxing.BinaryBitmap
import com.google.zxing.LuminanceSource
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.R
import org.soulbeet.app.data.LinkDeviceState
import org.soulbeet.app.data.LinkDeviceView
import org.soulbeet.app.data.LinkPhase
import org.soulbeet.app.data.PairingCode
import org.soulbeet.app.data.PairingFailure
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.LinkDeviceSheet
import org.soulbeet.app.ui.screens.qrSquares
import org.soulbeet.app.ui.screens.withStrong
import java.io.File

private const val SAMPLE_LINK =
    "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=SAMPLE-CODE-FOR-PICTURES-ONLY-NOT-A-REAL-ONE"

/** SOULBEET_SCREENSHOT_DIR saves the sheet in every state. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class LinkDeviceSheetTest {
    @get:Rule val compose = createComposeRule()

    private val pressed = mutableListOf<String>()
    private val code = PairingCode("pair-1", "https://music.example.com", SAMPLE_LINK, "K7P4-M9X2", 90, false)
    private val creating = LinkDeviceView(LinkPhase.Creating)
    private val live = LinkDeviceView(LinkPhase.Live, code, leftSecs = 85, lastsSecs = 90)
    private var state by mutableStateOf(LinkDeviceState("alice", code.serverUrl, isOpenHttp = false, view = creating))

    private val ends = mapOf(
        "expired" to LinkDeviceView(LinkPhase.Expired, lastsSecs = 90),
        "linked" to LinkDeviceView(LinkPhase.Linked("Living room TV"), lastsSecs = 90),
        "cancelled" to LinkDeviceView(LinkPhase.Cancelled, lastsSecs = 90),
        "failed" to LinkDeviceView(LinkPhase.Failed(PairingFailure.Unreachable)),
        "too-many" to LinkDeviceView(LinkPhase.Failed(PairingFailure.TooMany(42)), leftSecs = 42),
    )

    private fun open() {
        compose.setContent {
            SoulbeetTheme {
                LinkDeviceSheet(
                    state,
                    onClose = { pressed += "close" },
                    onAgain = { pressed += "again" },
                    onDone = { pressed += "done" },
                    onCheck = { pressed += "check" },
                )
            }
        }
        compose.focusSheet()
    }

    private fun show(view: LinkDeviceView) {
        compose.runOnIdle { state = state.copy(view = view) }
        compose.waitForIdle()
    }

    private fun drawn(): Bitmap = compose.runOnIdle {
        val screen = WindowInspector.getGlobalWindowViews().last()
        Bitmap.createBitmap(screen.width, screen.height, Bitmap.Config.ARGB_8888).also { screen.draw(Canvas(it)) }
    }

    private fun save(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        File(dir).mkdirs()
        File(dir, "android-$name.png").outputStream().use { drawn().compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    /** Where the two buttons and the cross are, apart from the inner ends of the buttons. */
    private fun places(left: String, right: String): List<Float> {
        val a = compose.onNode(hasText(left) and hasClickAction()).getUnclippedBoundsInRoot()
        val b = compose.onNode(hasText(right) and hasClickAction()).getUnclippedBoundsInRoot()
        val cross = compose.onNodeWithContentDescription(string(R.string.android_common_close))
            .getUnclippedBoundsInRoot()
        return listOf(a.left, a.top, a.bottom, b.right, b.top, b.bottom, cross.left, cross.top).map { it.value }
    }

    private fun string(id: Int, vararg values: Any): String =
        InstrumentationRegistry.getInstrumentation().targetContext.getString(id, *values)

    private fun assertNothingMoves(name: String) {
        open()
        val cancel = string(R.string.android_common_cancel)
        val next = string(R.string.settings_link_device_generate_new)
        val retry = string(R.string.downloads_try_again)
        val another = string(R.string.settings_link_device_link_another)
        val done = string(R.string.android_common_done)
        val start = places(cancel, next)
        println("$name: cancel ${start.take(3)}, next ${start.subList(3, 6)}, close ${start.drop(6)}")
        save("$name-loading")
        show(live)
        assertEquals("code of $name", start, places(cancel, next))
        save("$name-code")
        for ((phase, view) in ends) {
            show(view)
            val now = when (view.phase) {
                is LinkPhase.Linked -> places(another, done)
                is LinkPhase.Failed -> places(cancel, retry)
                else -> places(cancel, next)
            }
            assertEquals("$phase of $name", start, now)
            compose.onNodeWithTag("link-device-outcome").assertIsDisplayed()
            compose.onAllNodesWithTag("link-device-code").fetchSemanticsNodes().let { assertTrue(it.isEmpty()) }
            save("$name-$phase")
        }
    }

    @Test
    fun nothingMovesFromTheFirstMomentToTheEndOfACode() = assertNothingMoves("phone")

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingMovesOnANarrowPhone() = assertNothingMoves("narrow")

    @Test
    @Config(qualifiers = "fr-w320dp-h640dp-xhdpi")
    fun nothingMovesOnANarrowPhoneInFrench() = assertNothingMoves("narrow-fr")

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun nothingMovesInGerman() = assertNothingMoves("phone-de")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun nothingMovesOnANarrowPhoneInRussian() = assertNothingMoves("narrow-ru")

    @Test
    @Config(qualifiers = "en-w1280dp-h800dp-xhdpi")
    fun nothingMovesOnATablet() = assertNothingMoves("tablet")

    @Test
    fun everythingLiesOnTheSameTwoLines() {
        open()
        show(live)
        val left = 20f
        val right = 390f - 20f
        val title = compose.onNodeWithText("Link a Device").getUnclippedBoundsInRoot()
        assertEquals(left, title.left.value, 0.5f)
        val cross = compose.onNodeWithContentDescription("Close").getUnclippedBoundsInRoot()
        assertEquals(right, cross.right.value - (48 - 18) / 2f, 2.1f)
        val qr = compose.onNodeWithContentDescription("Device pairing QR code").getUnclippedBoundsInRoot()
        assertEquals(195f, (qr.left.value + qr.right.value) / 2, 0.5f)
        val shown = compose.onNodeWithTag("link-device-code", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals(left + 12, shown.left.value, 0.5f)
        val copy = compose.onNode(hasText("Copy") and hasClickAction()).assertHeightIsAtLeast(48.dp)
        assertEquals(right - 4, copy.getUnclippedBoundsInRoot().right.value, 0.5f)
        val next = compose.onNode(hasText("Generate new code") and hasClickAction()).assertHeightIsAtLeast(48.dp)
        assertEquals(right, next.getUnclippedBoundsInRoot().right.value, 0.5f)
        val cancel = compose.onNodeWithText("Cancel", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals(left, cancel.left.value, 0.5f)
    }

    @Test
    fun theDrawnSquaresLeadToThisServer() {
        open()
        show(live)
        val picture = drawn()
        val pixels = IntArray(picture.width * picture.height)
        picture.getPixels(pixels, 0, picture.width, 0, 0, picture.width, picture.height)
        val source: LuminanceSource = RGBLuminanceSource(picture.width, picture.height, pixels)
        assertEquals(SAMPLE_LINK, QRCodeReader().decode(BinaryBitmap(HybridBinarizer(source))).text)
        assertNull(qrSquares(""))
    }

    @Test
    fun aCodeWithoutSquaresIsOnlyTyped() {
        open()
        show(live.copy(code = PairingCode("pair-1", code.serverUrl, "", "K7P4-M9X2", 90, false)))
        compose.onNodeWithText("Use the 8-character code instead.").assertIsDisplayed()
        compose.onNodeWithText("and type this code", substring = true).assertIsDisplayed()
        save("phone-no-qr")
    }

    @Test
    fun anOpenConnectionIsNamedBeforeTheCode() {
        state = state.copy(address = "http://music.example.com", isOpenHttp = true)
        open()
        val warning = compose.onNodeWithText("unencrypted HTTP connection", substring = true).assertIsDisplayed()
        show(live)
        val qr = compose.onNodeWithContentDescription("Device pairing QR code").getUnclippedBoundsInRoot()
        assertTrue(warning.getUnclippedBoundsInRoot().bottom < qr.top)
        save("phone-http")
    }

    @Test
    fun theCodeIsCopiedAsASecret() {
        open()
        show(live)
        compose.onNode(hasText("Copy") and hasClickAction()).performClick()
        val clipboard = InstrumentationRegistry.getInstrumentation().targetContext
            .getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        compose.runOnIdle {
            val clip = clipboard.primaryClip!!
            assertEquals("K7P4-M9X2", clip.getItemAt(0).text.toString())
            assertTrue(clip.description.extras.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE))
        }
        compose.onNode(hasText("Copied") and hasClickAction()).assertIsDisplayed()
        save("phone-copied")
        compose.mainClock.advanceTimeBy(2_100)
        compose.onNode(hasText("Copy") and hasClickAction()).assertIsDisplayed()
    }

    @Test
    fun aCodeThatCannotBeCheckedSaysSoInTheSamePlace() {
        open()
        show(live)
        val time = compose.onNodeWithText("01:25 remaining").getUnclippedBoundsInRoot()
        show(live.copy(leftSecs = 74, unchecked = true))
        assertEquals(time.top, compose.onNodeWithText("01:14 remaining").getUnclippedBoundsInRoot().top)
        compose.onNodeWithText("Couldn't check this code.").assertIsDisplayed()
        save("phone-unchecked")
        compose.onNodeWithContentDescription("Check again")
            .assertWidthIsAtLeast(48.dp).assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("check"), pressed)
        show(live.copy(leftSecs = 12))
        save("phone-last-seconds")
    }

    @Test
    fun everyButtonDoesWhatItSays() {
        open()
        compose.onNode(hasText("Generate new code") and hasClickAction()).assertIsNotEnabled()
        show(ends.getValue("too-many"))
        compose.onNodeWithText("You can try again in 0:42.", substring = true).assertIsDisplayed()
        compose.onNode(hasText("Try again") and hasClickAction()).assertIsNotEnabled()
        show(ends.getValue("too-many").copy(leftSecs = 0))
        compose.onNode(hasText("Try again") and hasClickAction()).assertIsEnabled().performClick()
        show(ends.getValue("expired"))
        compose.onNode(hasText("Generate new code") and hasClickAction()).performClick()
        compose.onNode(hasText("Cancel") and hasClickAction()).performClick()
        show(ends.getValue("linked"))
        compose.onNodeWithText("Connected to Living room TV").assertIsDisplayed()
        compose.onNode(hasText("Link another device") and hasClickAction()).performClick()
        compose.onNode(hasText("Done") and hasClickAction()).performClick()
        assertEquals(listOf("again", "again", "close", "again", "done"), pressed)
        compose.onNode(hasContentDescription("Connected to Living room TV")).assertExists()
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun largeWordsAreWrappedAndNotCut() {
        RuntimeEnvironment.setFontScale(1.6f)
        open()
        show(live)
        save("narrow-large-words")
        compose.onNodeWithTag("link-device-code", useUnmergedTree = true).performScrollTo().assertIsDisplayed()
        compose.onNodeWithContentDescription("Copy").assertWidthIsAtLeast(40.dp)
        val next = compose.onNode(hasText("Generate new code") and hasClickAction()).getUnclippedBoundsInRoot()
        val cancel = compose.onNode(hasText("Cancel") and hasClickAction()).getUnclippedBoundsInRoot()
        assertTrue("$cancel $next", cancel.right <= next.left && next.right <= 300.dp)
    }

    @Test
    fun theNameStandsOutInEveryTranslation() {
        val bold = SpanStyle(fontWeight = FontWeight.Bold)
        val text = withStrong("Sign in as <strong>alice</strong> there.", bold)
        assertEquals("Sign in as alice there.", text.text)
        assertEquals(listOf("alice"), text.spanStyles.map { text.text.substring(it.start, it.end) })
        assertEquals("No name", withStrong("No name", bold).text)
    }
}
