package org.soulbeet.app.ui

import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.content.ContextWrapper
import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import android.view.ViewGroup
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasNoClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.VerbatimTtsAnnotation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.core.view.children
import androidx.test.platform.app.InstrumentationRegistry
import com.google.zxing.BinaryBitmap
import com.google.zxing.LuminanceSource
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.ClockReading
import org.soulbeet.app.data.LinkDeviceController
import org.soulbeet.app.data.LinkDeviceState
import org.soulbeet.app.data.LinkDeviceView
import org.soulbeet.app.data.LinkPhase
import org.soulbeet.app.data.PairingAnswer
import org.soulbeet.app.data.PairingCode
import org.soulbeet.app.data.PairingFailure
import org.soulbeet.app.data.PairingServer
import org.soulbeet.app.data.PairingState
import org.soulbeet.app.data.PairingStatus
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.LinkDeviceSheet
import org.soulbeet.app.ui.screens.qrSquares
import org.soulbeet.app.ui.screens.withStrong

private const val SAMPLE_LINK =
    "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=SAMPLE-CODE-FOR-PICTURES-ONLY-NOT-A-REAL-ONE"
private const val HOME = "https://music.example.com"

/** SOULBEET_SCREENSHOT_DIR saves the sheet in every state. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class LinkDeviceSheetTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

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
        "choose-password" to LinkDeviceView(LinkPhase.Failed(PairingFailure.ChoosePassword)),
        "signed-out" to LinkDeviceView(LinkPhase.Failed(PairingFailure.SignedOut)),
    )

    private var context: Context? = null
    private var notice by mutableStateOf<UiNotice?>(null)

    @Composable
    private fun Sheet() {
        CompositionLocalProvider(LocalContext provides (context ?: LocalContext.current)) {
            SoulbeetTheme {
                LinkDeviceSheet(
                    state,
                    onClose = { pressed += "close" },
                    onAgain = { pressed += "again" },
                    onCheck = { pressed += "check" },
                    notice = notice,
                )
            }
        }
    }

    /** Before the sheet opens, whose window does not ask the page. */
    private fun useKeyboard() = InstrumentationRegistry.getInstrumentation().setInTouchMode(false)

    private fun open() {
        compose.setContent { Sheet() }
        compose.focusSheet()
    }

    /** With the clock moved by hand, without which the wheel stands still. */
    private fun openTurning() {
        compose.mainClock.autoAdvance = false
        open()
        compose.mainClock.advanceTimeBy(2_000)
    }

    private fun show(view: LinkDeviceView) {
        compose.runOnIdle { state = state.copy(view = view) }
        compose.waitForIdle()
        if (!compose.mainClock.autoAdvance) compose.mainClock.advanceTimeBy(500)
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

    private fun layoutOf(words: String): TextLayoutResult {
        val laid = mutableListOf<TextLayoutResult>()
        compose.onNode(hasText(words) and hasAnyAncestor(hasClickAction()), useUnmergedTree = true)
            .assertIsDisplayed()
            .fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!(laid)
        return laid.single()
    }

    private fun assertNothingMoves(name: String) {
        openTurning()
        val cancel = string(R.string.android_common_cancel)
        val next = string(R.string.settings_link_device_generate_new)
        val retry = string(R.string.downloads_try_again)
        val another = string(R.string.settings_link_device_link_another)
        val done = string(R.string.android_common_done)
        val start = places(cancel, next)
        save("$name-loading")
        show(live)
        assertEquals("code of $name", start, places(cancel, next))
        save("$name-code")
        show(LinkDeviceView(LinkPhase.Checking, lastsSecs = 90))
        assertEquals("hidden code of $name", start, places(cancel, next))
        save("$name-after-sleep")
        for ((phase, view) in ends) {
            show(view)
            val (leave, make) = when (view.phase) {
                is LinkPhase.Linked -> done to another
                is LinkPhase.Failed -> cancel to retry
                else -> cancel to next
            }
            assertEquals("$phase of $name", start, places(leave, make))
            assertEquals("lines of $make", 1, layoutOf(make).lineCount)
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
        // The cross is 14 dp wide in the middle of its target.
        assertEquals(right, (cross.left.value + cross.right.value) / 2 + 7, 0.5f)
        assertEquals((title.top.value + title.bottom.value) / 2, (cross.top.value + cross.bottom.value) / 2, 0.5f)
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
        compose.onNodeWithText("Use the 8\u2011character code instead.").assertIsDisplayed()
        compose.onNodeWithText("and type this code", substring = true).assertIsDisplayed()
        compose.onNodeWithText("No camera?", substring = true).assertDoesNotExist()
        compose.onNodeWithText("It works once and until you make a new one.").assertExists()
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
    fun aRefusedClipboardSaysWhatToDoInstead() {
        val refusing = object : ContextWrapper(InstrumentationRegistry.getInstrumentation().targetContext) {
            override fun getSystemService(name: String): Any? =
                if (name == Context.CLIPBOARD_SERVICE) throw SecurityException() else super.getSystemService(name)
        }
        context = refusing
        open()
        show(live)
        compose.onNode(hasText("Copy") and hasClickAction()).performClick()
        compose.onNode(hasText("Select and copy the code manually.") and hasNoClickAction()).assertIsDisplayed()
        compose.onNode(hasText("Copy") and hasClickAction()).assertIsDisplayed()
        save("phone-copy-denied")
    }

    @Test
    fun anAddressNoOtherDeviceCanReachIsNamedBeforeTheCode() {
        state = state.copy(address = "http://localhost:9765")
        openTurning()
        compose.onNodeWithText("Other devices can't reach it.", substring = true).assertIsDisplayed()
        save("phone-loopback")
    }

    @Test
    fun aCodeThatCannotBeCheckedSaysSoInTheSamePlace() {
        open()
        show(live)
        val time = compose.onNodeWithText("1:25 remaining").getUnclippedBoundsInRoot()
        show(live.copy(leftSecs = 74, unchecked = true))
        assertEquals(time.top, compose.onNodeWithText("1:14 remaining").getUnclippedBoundsInRoot().top)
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
        show(ends.getValue("linked"))
        compose.onNodeWithText("Connected to Living room TV").assertIsDisplayed()
        compose.onNode(hasText("Link another device") and hasClickAction()).performClick()
        compose.onNode(hasText("Done") and hasClickAction()).performClick()
        compose.waitUntil { "close" in pressed }
        assertEquals(listOf("again", "again", "again", "close"), pressed)
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun largeWordsAreWrappedAndNotCut() {
        RuntimeEnvironment.setFontScale(1.6f)
        open()
        show(live)
        save("narrow-large-words")
        compose.onNodeWithTag("link-device-code", useUnmergedTree = true).performScrollTo().assertIsDisplayed()
        compose.onNodeWithContentDescription("Copy").assertWidthIsAtLeast(48.dp).assertHeightIsAtLeast(48.dp)
        val next = compose.onNode(hasText("Generate new code") and hasClickAction()).getUnclippedBoundsInRoot()
        val cancel = compose.onNode(hasText("Cancel") and hasClickAction()).getUnclippedBoundsInRoot()
        assertTrue("$cancel $next", cancel.right <= next.left || next.bottom <= cancel.top)
        assertTrue("$next", next.right <= 300.dp)
    }

    @Test
    fun theNameStandsOutInEveryTranslation() {
        val bold = SpanStyle(fontWeight = FontWeight.Bold)
        val text = withStrong("Sign in as <strong>alice</strong> there.", bold)
        assertEquals("Sign in as alice there.", text.text)
        assertEquals(listOf("alice"), text.spanStyles.map { text.text.substring(it.start, it.end) })
        assertEquals("No name", withStrong("No name", bold).text)
    }

    /** A server that makes a code at once and says how it is. */
    private class Server : PairingServer {
        var made = 0
        var status = PairingStatus(PairingState.PENDING)

        override suspend fun create(): PairingAnswer<PairingCode> {
            made += 1
            return PairingAnswer.Told(
                PairingCode("pair-$made", "https://music.example.com", SAMPLE_LINK, "K7P4-M9X2", 90, false),
            )
        }

        override suspend fun status(id: String) = PairingAnswer.Told(status)

        override suspend fun revoke(id: String) = PairingAnswer.Told(Unit)
    }

    private lateinit var controller: LinkDeviceController

    /** The sheet with the controller behind it, over a page as in the app. */
    private fun openWith(server: Server) {
        compose.setContent {
            val scope = rememberCoroutineScope()
            controller = remember {
                LinkDeviceController(scope) {
                    ClockReading(compose.mainClock.currentTime, compose.mainClock.currentTime)
                }
            }
            LaunchedEffect(Unit) { controller.open(server, "alice", HOME, isOpenHttp = false) }
            val link by controller.state.collectAsState()
            SoulbeetTheme {
                link?.let {
                    LinkDeviceSheet(
                        it,
                        onClose = controller::close,
                        onAgain = controller::again,
                        onCheck = controller::checkAgain,
                    )
                }
            }
        }
        compose.focusSheet()
    }

    private fun link(server: Server) {
        server.status = PairingStatus(PairingState.REDEEMED, "Living room TV")
        compose.mainClock.advanceTimeBy(2_300)
        compose.onNodeWithText("Connected to Living room TV").assertIsDisplayed()
    }

    private fun tap(at: Offset) = compose.onNode(isDialog()).performTouchInput { click(at) }

    private fun middleOf(name: String): Offset =
        compose.onNode(hasText(name) and hasClickAction()).fetchSemanticsNode().boundsInRoot.center

    @Test
    fun cancelPressedAsADeviceIsLinkedLeavesAndMakesNoCode() {
        val server = Server()
        openWith(server)
        val cancel = middleOf("Cancel")
        link(server)
        tap(cancel)
        compose.waitUntil { controller.state.value == null }
        assertEquals(1, server.made)
    }

    /** The second touch stops the sheet, which is already on its way down. */
    @Test
    fun aVeryFastDoubleTapOnCancelOrDoneStillCloses() {
        val server = Server()
        openWith(server)
        for (name in listOf("Cancel", "Done")) {
            if (name == "Done") {
                compose.runOnIdle { controller.open(server, "alice", HOME, isOpenHttp = false) }
                compose.focusSheet()
                link(server)
            }
            val place = middleOf(name)
            compose.mainClock.autoAdvance = false
            tap(place)
            compose.mainClock.advanceTimeBy(40)
            tap(place)
            compose.mainClock.advanceTimeBy(1_500)
            compose.runOnIdle { assertNull("open after two taps on $name", controller.state.value) }
            compose.mainClock.autoAdvance = true
        }
    }

    @Test
    fun linkAnotherDevicePressedTwiceMakesOneCodeAndKeepsTheSheet() {
        val server = Server()
        openWith(server)
        link(server)
        server.status = PairingStatus(PairingState.PENDING)
        val another = middleOf("Link another device")
        tap(another)
        compose.mainClock.advanceTimeBy(150)
        tap(another)
        compose.mainClock.advanceTimeBy(1_000)
        assertEquals(LinkPhase.Live, controller.state.value?.view?.phase)
        assertEquals(2, server.made)
    }

    /** What a screen reader was told, one after the other. */
    private fun heard(): () -> String = {
        compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)).fetchSemanticsNode()
            .config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString().orEmpty()
    }

    @Test
    fun theLastThirtySecondsAreSaidOnceAndCopyingDoesNotRepeatThem() {
        openWith(Server())
        val said = heard()
        val all = mutableListOf(said())
        fun pass(ms: Long) = repeat((ms / 250).toInt()) {
            compose.mainClock.advanceTimeBy(250)
            said().let { if (it != all.last()) all += it }
        }
        pass(62_000)
        compose.onNode(hasText("Copy") and hasClickAction()).performClick()
        pass(10_000)
        assertEquals(
            listOf("Code ready", "The code expires in 30 seconds.", "Copied"),
            all.filter { it.isNotEmpty() },
        )
    }

    @Test
    fun theCodeIsReadCharacterByCharacter() {
        open()
        show(live)
        val text = compose.onNodeWithTag("link-device-code", useUnmergedTree = true).fetchSemanticsNode()
            .config[SemanticsProperties.Text].single()
        val apart = text.getTtsAnnotations(0, text.length).single()
        assertEquals("K7P4M9X2", (apart.item as VerbatimTtsAnnotation).verbatim)
        assertEquals("K7P4-M9X2", text.text)
    }

    @Test
    fun theSheetIsNamedByItsHeading() {
        open()
        show(ends.getValue("expired"))
        compose.onNode(SemanticsMatcher.expectValue(SemanticsProperties.PaneTitle, "Pairing code expired"))
            .assertExists()
    }

    @Test
    fun checkAgainKeepsItsNameWhileItChecks() {
        open()
        show(live.copy(unchecked = true, asking = true))
        compose.onNode(hasContentDescription("Check again") and hasClickAction()).assertExists()
    }

    @Test
    fun thePhoneStaysLightWhileACodeIsShown() {
        open()
        val sheet = { WindowInspector.getGlobalWindowViews().any { it.keepsScreenOn() } }
        show(live)
        assertTrue(compose.runOnIdle(sheet))
        show(ends.getValue("expired"))
        assertFalse(compose.runOnIdle(sheet))
    }

    private fun View.keepsScreenOn(): Boolean =
        keepScreenOn || (this is ViewGroup && children.any { it.keepsScreenOn() })

    /** Everything there is to press or to scan can be brought into view as a whole. */
    private fun assertAllCanBeReached(name: String, scale: Float) {
        RuntimeEnvironment.setFontScale(scale)
        open()
        val start = compose.onNode(isDialog()).fetchSemanticsNode().size
        show(live)
        save("$name-code")
        val code = compose.onNodeWithTag("link-device-code", useUnmergedTree = true)
        val lines = mutableListOf<TextLayoutResult>()
        code.fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action!!(lines)
        assertEquals("lines of the code", 1, lines.single().lineCount)
        assertFalse("the code is cut", lines.single().hasVisualOverflow)
        val squares = compose.onNodeWithTag("link-device-tile", useUnmergedTree = true)
        for (part in listOf(squares, code)) {
            part.performScrollTo()
            val whole = part.getUnclippedBoundsInRoot()
            val seen = part.fetchSemanticsNode().boundsInRoot
            with(compose.density) {
                assertEquals("height in $name", (whole.bottom - whole.top).toPx(), seen.height, 1.5f)
                assertEquals("width in $name", (whole.right - whole.left).toPx(), seen.width, 1.5f)
            }
        }
        save("$name-code-scrolled")
        for (button in listOf(R.string.android_common_cancel, R.string.settings_link_device_generate_new)) {
            val words = string(button)
            val layout = layoutOf(words)
            for (line in 0 until layout.lineCount - 1) {
                assertEquals("$words broke inside a word", ' ', words[layout.getLineEnd(line) - 1])
            }
        }
        show(ends.getValue("linked"))
        save("$name-linked")
        assertEquals(start, compose.onNode(isDialog()).fetchSemanticsNode().size)
        compose.onNodeWithTag("link-device-outcome").assertIsDisplayed()
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun hugeWordsOnANarrowPhoneInGerman() = assertAllCanBeReached("huge-narrow-de", 2f)

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun hugeWordsOnANarrowPhoneInRussian() = assertAllCanBeReached("huge-narrow-ru", 2f)

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun hugeWordsInGerman() = assertAllCanBeReached("huge-phone-de", 2f)

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun hugeWordsInRussian() = assertAllCanBeReached("huge-phone-ru", 2f)

    @Test
    @Config(qualifiers = "en-w844dp-h390dp-land-xhdpi")
    fun aPhoneOnItsSide() = assertAllCanBeReached("side", 1f)

    @Test
    @Config(qualifiers = "ru-w640dp-h360dp-land-xhdpi")
    fun aLowPhoneOnItsSideInRussian() = assertAllCanBeReached("side-low-ru", 1f)

    @Test
    fun theFocusGoesToTheHeadingWhenItsButtonIsGone() {
        useKeyboard()
        open()
        show(live)
        compose.onNode(hasText("Copy") and hasClickAction()).requestFocus().assertIsFocused()
        show(ends.getValue("expired"))
        compose.onNodeWithText("Pairing code expired").assertIsFocused()
        show(live.copy(unchecked = true))
        compose.onNodeWithContentDescription("Check again").requestFocus().assertIsFocused()
        show(live)
        compose.onNodeWithText("Link a Device").assertIsFocused()
    }

    /** The longest translation, which needs more than the two lines of a short notice. */
    @Test
    @Config(qualifiers = "fr-w320dp-h640dp-xhdpi")
    fun aNoticeIsReadWholeInFrontOfTheCode() {
        open()
        show(live)
        val words = string(R.string.android_qr_already_signed_in, "alice")
        compose.runOnIdle { notice = UiNotice(words, isError = true) }
        val layout = layoutOf(words)
        assertFalse(layout.hasVisualOverflow)
        assertFalse(layout.isLineEllipsized(layout.lineCount - 1))
    }

    /** Turned to its side and back, with a code open and after a device was linked. */
    private fun assertStaysOpenWhenTurned(scale: Float) {
        RuntimeEnvironment.setFontScale(scale)
        useKeyboard()
        open()
        val upright = "en-w390dp-h844dp-port-xhdpi"
        for ((view, leave) in listOf(live to "Cancel", ends.getValue("linked") to "Done")) {
            show(view)
            if (view == live) {
                compose.onNodeWithTag("link-device-code", useUnmergedTree = true).performScrollTo()
                compose.onNode((hasText("Copy") or hasContentDescription("Copy")) and hasClickAction()).requestFocus()
            }
            for (side in listOf("en-w844dp-h390dp-land-xhdpi", upright)) {
                RuntimeEnvironment.setQualifiers(side)
                compose.activityRule.scenario.recreate()
                compose.activity.setContent { Sheet() }
                compose.focusSheet()
                compose.onNode(hasText(leave) and hasClickAction()).assertIsDisplayed()
                if (view == live) {
                    compose.onNodeWithTag("link-device-code", useUnmergedTree = true).performScrollTo().assertIsDisplayed()
                }
            }
        }
        assertEquals(emptyList<String>(), pressed)
    }

    @Test
    fun turningThePhoneKeepsTheSheetOpen() = assertStaysOpenWhenTurned(1f)

    @Test
    fun turningThePhoneWithHugeWordsKeepsTheSheetOpen() = assertStaysOpenWhenTurned(2f)
}
