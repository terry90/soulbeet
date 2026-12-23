package org.soulbeet.app.ui

import androidx.activity.ComponentDialog
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.dp
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DeviceMove
import org.soulbeet.app.MoveEnd
import org.soulbeet.app.MoveQuestion
import org.soulbeet.app.R
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.DeviceActions
import org.soulbeet.app.ui.screens.DevicesSheet
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.MediaPlaybackUiState

/** SOULBEET_SCREENSHOT_DIR saves every state of the sheet. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class DevicesSheetTest {
    @get:Rule val compose = createComposeRule()

    private fun holds(song: String, title: String, playing: Boolean) = buildPlaybackSnapshotFromState(
        MediaPlaybackUiState(
            currentTrackId = song, title = title, artist = "Avery Lane", isPlaying = playing,
            queueTrackIds = listOf(song), durationMs = 252_000L,
        ),
        104_000L, emptyList(), 0.5f, false, false, FfiConnectRepeatMode.OFF,
    )

    private fun device(id: String, name: String, platform: FfiDevicePlatform = FfiDevicePlatform.WEB) =
        FfiConnectDevice(id, name, platform, false, 1L, null)

    private val signalPath = holds("s1", "Signal Path", playing = true)
    private val nightBus = holds("s9", "Night Bus", playing = false)
    private val here = AppUiState(
        isBooting = false,
        config = PersistedAppConfig(deviceId = "phone", deviceName = "Pixel"),
        playback = MediaPlaybackUiState(
            currentTrackId = "s1", title = "Signal Path", artist = "Avery Lane", isPlaying = true,
            queueTrackIds = listOf("s1"), durationMs = 252_000L,
        ),
        connectState = FfiConnectState(
            true,
            listOf(
                device("phone", "Pixel", FfiDevicePlatform.ANDROID),
                device("k", "Kitchen"), device("l", "Living room"), device("b", "Bedroom", FfiDevicePlatform.DESKTOP),
            ),
            null, mapOf("l" to nightBus, "b" to holds("s1", "Signal Path", playing = false)),
        ),
        knownDevices = listOf("phone", "k", "l", "b"),
    )

    private fun AppUiState.controls(id: String, playing: Boolean = true) = copy(
        controlledDeviceId = id,
        connectState = connectState?.let { it.copy(snapshots = it.snapshots + (id to holds("s1", "Signal Path", playing))) },
    )

    private fun move(to: MoveEnd? = MoveEnd("k", "Kitchen"), from: MoveEnd? = null, moving: Boolean = true) =
        DeviceMove("m1", from, to, "s1", "Signal Path", true, 104_000L, 0L, moving)

    private val state = mutableStateOf(here)
    private val move = mutableStateOf<DeviceMove?>(null)
    private val question = mutableStateOf<MoveQuestion?>(null)
    private val asked = mutableListOf<String>()
    private var closed = 0

    private fun open(first: AppUiState = here, text: Float = 1f) {
        RuntimeEnvironment.setFontScale(text)
        state.value = first
        val actions = DeviceActions(
            moveTo = { id, replaces -> asked += "move $id $replaces" },
            control = { asked += "control $it" },
            closeQuestion = { asked += "close question" },
            tryAgain = { asked += "again" },
            stay = { asked += "stay" },
            rename = { asked += "name $it" },
            reconnect = { asked += "reconnect" },
            goOnline = { asked += "go online" },
        )
        compose.setContent {
            SoulbeetTheme { DevicesSheet(state.value, move.value, question.value, "test", actions, { closed++ }, {}) }
        }
        compose.focusSheet()
    }

    private fun back() {
        compose.runOnIdle { (ShadowDialog.getLatestDialog() as ComponentDialog).onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
    }

    private fun turn(to: () -> Unit) {
        compose.runOnIdle(to)
        compose.waitForIdle()
    }

    private fun string(id: Int, vararg args: Any) = RuntimeEnvironment.getApplication().getString(id, *args)
    private fun row(text: String) = compose.onNode(hasText(text) and hasClickAction())
    private fun says(text: String) = compose.onNodeWithText(text, substring = true).assertExists()

    @Test
    fun theCardSaysWhereTheMusicIsAndARowMovesItOrOnlyControls() {
        open()
        compose.saveScreen("devices-here")
        says("Playing on this phone")
        compose.onNodeWithText("Pixel").assertIsDisplayed()
        row("Nothing playing").assertHeightIsAtLeast(64.dp).performClick()
        row("Paused · Night Bus").assertHeightIsAtLeast(64.dp)
        row("Paused · Signal Path").assertHeightIsAtLeast(64.dp)
        compose.onNodeWithContentDescription("More for Kitchen").performClick()
        compose.onNodeWithText("Control without moving music").performClick()
        compose.runOnIdle { assertEquals(listOf("move k null", "control k"), asked) }
    }

    @Test
    fun aDeviceWithMusicOfItsOwnAsksWhichMusicPlays() {
        open()
        turn { question.value = MoveQuestion("l", nightBus) }
        compose.saveScreen("devices-question")
        says("What should play there?")
        row("Moves there from this phone. Replaces Night Bus and its queue.").performScrollTo().performClick()
        row("Already there. This phone pauses and controls Living room.").performScrollTo().performClick()
        row("What should play there?").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(listOf("move l s9", "control l", "close question"), asked) }
    }

    @Test
    fun nothingCanBeTappedWhileTheMusicMovesAndTheListenerDecidesWhenNobodyAnswers() {
        open()
        turn { state.value = here.copy(playback = here.playback.copy(isPlaying = false)); move.value = move() }
        compose.saveScreen("devices-moving")
        says("Moving to Kitchen…")
        says("Paused here for a moment")
        listOf("Kitchen", "Living room", "Bedroom").forEach { row(it).assertIsNotEnabled() }
        compose.onNodeWithText("Playing on Kitchen").assertDoesNotExist()

        turn { move.value = move(moving = false) }
        compose.saveScreen("devices-no-answer")
        says("Kitchen did not answer")
        says("Paused on this phone at 01:44")
        row("Play here").assertHeightIsAtLeast(48.dp).performClick()
        row("Try again").assertHeightIsAtLeast(48.dp).performClick()
        compose.runOnIdle { assertEquals(listOf("stay", "again"), asked) }

        val gone = here.connectState!!.run { copy(devices = devices.filter { it.deviceId != "k" }) }
        turn { state.value = state.value.copy(connectState = gone) }
        compose.onNodeWithText("Try again").assertDoesNotExist()
        row("No longer online").assertIsNotEnabled()
    }

    @Test
    fun theWayBackTakesTheRowOfTheDeviceThatPlays() {
        open()
        val place = row("Kitchen").getUnclippedBoundsInRoot()
        val next = row("Living room").getUnclippedBoundsInRoot()
        turn { state.value = here.controls("k") }
        compose.saveScreen("devices-controlling")
        says("Playing on Kitchen")
        says("You control it from here")
        assertEquals(place, row("This phone").getUnclippedBoundsInRoot())
        assertEquals(next, row("Living room").getUnclippedBoundsInRoot())
        row("This phone").performClick()
        compose.onNodeWithContentDescription("More for This phone").performClick()
        compose.onNodeWithText("Stop controlling Kitchen").performClick()
        compose.runOnIdle { assertEquals(listOf("move phone null", "control null"), asked) }
        turn { state.value = here.controls("k", playing = false) }
        says("Paused on Kitchen")
    }

    @Test
    fun duringABreakTheWayBackIsStillThere() {
        val controls = here.controls("k")
        open(controls)
        turn {
            state.value = controls.copy(
                awayDevice = controls.controlledDevice!!.copy(snapshot = signalPath), connectState = FfiConnectState(false, emptyList(), null, emptyMap()),
            )
        }
        compose.saveScreen("devices-away")
        says("Reconnecting to Kitchen…")
        row("This phone").performClick()
        compose.runOnIdle { assertEquals(listOf("move phone null"), asked) }
    }

    @Test
    fun aWayBackIsThereInEveryStateWhileAnotherDeviceIsControlled() {
        val controls = here.controls("k")
        val away = controls.copy(awayDevice = controls.controlledDevice)
        fun connected(vararg devices: FfiConnectDevice) = FfiConnectState(true, devices.toList(), null, emptyMap())
        val states = linkedMapOf(
            "it is here" to controls,
            "it is gone" to away.copy(connectState = connected(device("phone", "Pixel", FfiDevicePlatform.ANDROID))),
            "an empty list" to away.copy(connectState = connected()),
            "no connection" to away.copy(connectState = null),
            "connecting" to away.copy(connectState = null, isConnectingConnectWs = true),
        )
        open(controls)
        for ((what, now) in states) {
            turn { state.value = now }
            asked.clear()
            row("This phone").performClick()
            compose.onNodeWithContentDescription("More for This phone").performClick()
            compose.onNodeWithText("Stop controlling Kitchen").performClick()
            compose.runOnIdle { assertEquals(what, listOf("move phone null", "control null"), asked) }
        }
    }

    @Test
    fun withoutAnotherDeviceItSaysWhy() {
        val alone = here.connectState!!.copy(devices = listOf(device("phone", "Pixel", FfiDevicePlatform.ANDROID)))
        open(here.copy(connectState = alone, knownDevices = listOf("phone")))
        compose.saveScreen("devices-none")
        says("No other device is online")
        turn { state.value = here.copy(connectState = null, isConnectingConnectWs = true, knownDevices = emptyList()) }
        says("Looking for devices…")
        turn { state.value = here.copy(connectState = null, knownDevices = emptyList()) }
        compose.saveScreen("devices-unreachable")
        says("Devices can’t be reached")
        says("Your music keeps playing here.")
        row("Reconnect").assertHeightIsAtLeast(48.dp).performClick()
        turn { state.value = here.copy(config = here.config.copy(offlineOnly = true)) }
        says("Offline only")
        row("Go online").assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("Kitchen").assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf("reconnect", "go online"), asked) }
    }

    @Test
    fun thePhoneGetsAnotherNameInItsOwnLine() {
        open()
        compose.onNodeWithContentDescription("Rename this device").performClick()
        val field = compose.onNode(hasSetTextAction())
        compose.saveScreen("devices-rename")
        field.performTextReplacement(" ")
        compose.onNodeWithContentDescription("Save device name").assertIsNotEnabled()
        field.performTextReplacement(" Garden phone ")
        compose.onNodeWithContentDescription("Save device name").performClick()
        field.assertDoesNotExist()
        compose.onNodeWithContentDescription("Rename this device").performClick()
        compose.onNodeWithContentDescription("Cancel rename").performClick()
        compose.onNodeWithContentDescription("Rename this device").performClick()
        back()
        field.assertDoesNotExist()
        assertEquals("the name first", 0, closed)
        back()
        assertEquals(1, closed)
        compose.runOnIdle { assertEquals(listOf("name Garden phone"), asked) }
    }

    @Test
    fun twoDevicesOfOneNameKeepTheirNumbers() {
        fun with(vararg devices: FfiConnectDevice) = here.connectState!!.copy(devices = devices.toList())
        val (one, two) = device("k", "Kitchen") to device("k2", "Kitchen")
        open(here.copy(connectState = with(two, one), knownDevices = listOf("k", "k2")))
        row("Kitchen").performClick()
        row("Kitchen (2)").performClick()
        turn { state.value = state.value.copy(connectState = with(two)) }
        ShadowSystemClock.advanceBy(Duration.ofMillis(501))
        row("Kitchen (2)").performClick()
        compose.runOnIdle { assertEquals(listOf("move k null", "move k2 null", "move k2 null"), asked) }
    }

    @Test
    fun nothingMovesWhileTheMusicDoes() = checkNothingMoves("plain", 1f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingMovesOnANarrowPhoneWithLargeText() = checkNothingMoves("narrow-en", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun nothingMovesInGerman() = checkNothingMoves("narrow-de", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun nothingMovesInRussian() = checkNothingMoves("narrow-ru", 2f)

    /** The title, the end of the card and the rows below it stay where they were. */
    private fun checkNothingMoves(case: String, text: Float) {
        open(text = text)
        fun heading(id: Int) = compose.onNode(hasText(string(id)) and SemanticsMatcher.keyIsDefined(SemanticsProperties.Heading))
        fun places() = heading(R.string.player_devices_title).getUnclippedBoundsInRoot().top to
            row("Living room").getUnclippedBoundsInRoot().top
        val before = places()
        val label = heading(R.string.player_devices_move_to).getUnclippedBoundsInRoot()
        compose.saveScreen("devices-$case-here")
        val paused = here.copy(playback = here.playback.copy(isPlaying = false))
        val steps = listOf<Pair<String, () -> Unit>>(
            "moving" to { state.value = paused; move.value = move() },
            "no-answer" to { move.value = move(moving = false) },
            "there" to { move.value = null; state.value = paused.controls("k") },
            "back" to { move.value = move(to = null, from = MoveEnd("k", "Kitchen")) },
            "here" to { move.value = null; state.value = here },
        )
        for ((name, step) in steps) {
            turn(step)
            compose.saveScreen("devices-$case-$name")
            assertEquals(name, before, places())
        }
        turn { move.value = move(moving = false); state.value = paused }
        listOf(R.string.player_play_here, R.string.player_devices_try_again).forEach { id ->
            val button = row(string(id)).getUnclippedBoundsInRoot()
            assertTrue("$button ends with the label $label", button.bottom <= label.bottom + 9.dp)
        }
    }
}
