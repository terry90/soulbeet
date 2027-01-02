package org.soulbeet.app.ui

import androidx.activity.ComponentDialog
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.SemanticsPropertyKey
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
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
import org.soulbeet.app.KnownDevices
import org.soulbeet.app.MemberRemoteState
import org.soulbeet.app.MoveEnd
import org.soulbeet.app.MoveQuestion
import org.soulbeet.app.R
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.shortName
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.DeviceActions
import org.soulbeet.app.ui.screens.DevicesSheet
import org.soulbeet.app.ui.screens.MemberActions
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiMemberAccess
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiMemberGrant
import org.soulbeet.core.FfiMemberPlayer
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
    ).known()

    private fun AppUiState.known() =
        copy(knownDevices = KnownDevices().meet(connectState, config.deviceId))

    private fun AppUiState.controls(id: String, playing: Boolean = true) = copy(
        controlledDeviceId = id,
        connectState = connectState?.let { it.copy(snapshots = it.snapshots + (id to holds("s1", "Signal Path", playing))) },
    )

    private fun move(to: MoveEnd? = MoveEnd("k", "Kitchen"), from: MoveEnd? = null, moving: Boolean = true) =
        DeviceMove("m1", from, to, "s1", "Signal Path", true, 104_000uL, 0uL, moving)

    private val state = mutableStateOf(here)
    private val member = FfiMemberPlayer("a", "first", "Alex", "Television", "Morning Loop", "River", true, 12_000uL, 180_000uL, 0.4f)
    private val members = mutableStateOf(MemberRemoteState(access = FfiMemberAccess("rev", emptyList())))
    private val sent = mutableListOf<Pair<String, FfiMemberAction>>()
    private val move = mutableStateOf<DeviceMove?>(null)
    private val question = mutableStateOf<MoveQuestion?>(null)
    private val asked = mutableListOf<String>()
    private var closed = 0
    private var answers: (String) -> Unit = {}

    private fun open(first: AppUiState = here, text: Float = 1f) {
        RuntimeEnvironment.setFontScale(text)
        state.value = first
        val actions = DeviceActions(
            moveTo = { id, replaces ->
                asked += "move $id $replaces"
                answers(id)
            },
            control = { asked += "control $it" },
            closeQuestion = { asked += "close question" },
            tryAgain = { asked += "again" },
            stay = { asked += "stay" },
            rename = { asked += "name $it" },
            reconnect = { asked += "reconnect" },
            goOnline = { asked += "go online" },
            cast = { asked += "cast" },
            members = MemberActions(
                grant = { revision, id, name -> asked += "grant $revision $id $name" },
                revoke = { revision, id -> asked += "revoke $revision $id" },
                control = { player, command -> sent += player.session to command },
                refresh = { asked += "refresh" },
            ),
        )
        compose.setContent {
            SoulbeetTheme { DevicesSheet(state.value, move.value, question.value, "test", actions, { closed++ }, {}, members.value) }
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

    /** The next press of a listener, and not the second tap of a double tap. */
    private fun SemanticsNodeInteraction.press() {
        ShadowSystemClock.advanceBy(Duration.ofMillis(501))
        performClick()
    }

    private fun SemanticsNodeInteraction.center() = fetchSemanticsNode().boundsInRoot.center

    /** A finger comes down there, whatever stands there by now. */
    private fun tap(at: Offset, after: Long) {
        ShadowSystemClock.advanceBy(Duration.ofMillis(after))
        compose.onAllNodes(isRoot()).onLast().performTouchInput { click(at) }
        compose.waitForIdle()
    }

    private fun string(id: Int, vararg args: Any) = RuntimeEnvironment.getApplication().getString(id, *args)
    private fun row(text: String) = compose.onNode(hasText(text) and hasClickAction())
    private fun answer(text: String) = compose.onNode(hasText(text, substring = true) and hasClickAction())
    private fun says(text: String) = compose.onNodeWithText(text, substring = true).assertExists()

    @Test
    fun castUsesItsOwnChooserAndNamesTheSpeakerWithoutMovingTheQueue() {
        val phone = here.copy(playback = here.playback.copy(castAvailable = true))
        open(phone)
        compose.saveScreen("devices-cast")
        row("Google Cast").assertHeightIsAtLeast(48.dp).press()
        compose.runOnIdle { assertEquals(listOf("cast"), asked) }
        turn { state.value = phone.copy(playback = phone.playback.copy(castName = "Downstairs")) }
        says("Playing on Downstairs")
        compose.saveScreen("devices-casting")
        turn { state.value = phone.controls("k") }
        compose.onNodeWithText("Google Cast").assertDoesNotExist()
        turn { state.value = phone.copy(config = phone.config.copy(offlineOnly = true)) }
        compose.onNodeWithText("Google Cast").assertDoesNotExist()
    }

    @Test
    fun sharesOnlyTheChosenDeviceAndCanRevokeAfterItGoesOffline() {
        open()
        row(string(R.string.member_share)).press()
        row(string(R.string.member_allow)).assertIsNotEnabled()
        row(string(R.string.member_device)).press()
        row("Living room").press()
        says(string(R.string.member_web))
        compose.onNode(hasSetTextAction()).performTextReplacement("  Sam  ")
        compose.saveScreen("devices-share")
        row(string(R.string.member_allow)).press()
        val grant = FfiMemberGrant("live", "l", "Living room", "Sam")
        turn {
            members.value = MemberRemoteState(access = FfiMemberAccess("updated", listOf(grant)))
            state.value = here.copy(connectState = null)
        }
        compose.onNodeWithText("Sam").assertIsDisplayed()
        compose.onNodeWithContentDescription("Remove access · Sam · Living room").press()
        compose.runOnIdle { assertEquals(listOf("grant rev l Sam", "revoke updated live"), asked) }
        back()
        row("Kitchen").assertExists()
        assertEquals(0, closed)
    }

    @Test
    fun memberControlsDoNotMoveMusicAndDisappearOnRevocation() {
        members.value = members.value.copy(players = listOf(member))
        open()
        compose.saveScreen("devices-with-player")
        row(member.deviceName).performScrollTo().press()
        compose.saveScreen("devices-member-remote")
        says(member.title)
        compose.onNodeWithText("Signal Path").assertDoesNotExist()
        compose.onNodeWithContentDescription("Pause").press()
        compose.onNodeWithContentDescription("Next track").press()
        compose.onNodeWithContentDescription("Previous track").press()
        compose.onNodeWithContentDescription(string(R.string.player_seek_aria))
            .performSemanticsAction(SemanticsActions.SetProgress) { it(0.5f) }
        compose.onNodeWithContentDescription(string(R.string.player_volume_aria))
            .performSemanticsAction(SemanticsActions.SetProgress) { it(0.7f) }
        turn {
            members.value = members.value.copy(players = listOf(member.copy(playing = false, session = "paused", volume = null)))
        }
        compose.onNodeWithContentDescription("Next track").assertIsNotEnabled()
        compose.onNodeWithContentDescription("Previous track").assertIsNotEnabled()
        compose.onNodeWithContentDescription(string(R.string.player_volume_aria)).assertDoesNotExist()
        compose.onNodeWithContentDescription("Play").press()
        turn { members.value = members.value.copy(players = emptyList()) }
        compose.onNodeWithText(member.title).assertDoesNotExist()
        compose.onNodeWithText(member.deviceName).assertDoesNotExist()
        compose.mainClock.advanceTimeBy(4_100)
        turn { members.value = members.value.copy(players = listOf(member)) }
        compose.onNodeWithText(member.title).assertDoesNotExist()
        compose.onNodeWithText("Signal Path").assertExists()
        compose.runOnIdle {
            assertTrue(asked.isEmpty())
            assertEquals(
                listOf(
                    "first" to FfiMemberAction.Pause, "first" to FfiMemberAction.Next, "first" to FfiMemberAction.Previous,
                    "first" to FfiMemberAction.Seek(90_000uL), "first" to FfiMemberAction.Volume(0.7f),
                    "paused" to FfiMemberAction.Play,
                ),
                sent,
            )
        }
    }

    @Test
    fun anExpiredSessionClosesSharingWithoutWaitingForTheNetwork() {
        open()
        row(string(R.string.member_share)).press()
        turn {
            state.value = state.value.copy(needsSignIn = true)
            members.value = MemberRemoteState()
        }
        compose.onNodeWithText(string(R.string.member_share)).assertDoesNotExist()
        row("Kitchen").assertExists()
    }

    @Test
    fun theSharedSlidersAcceptTapsAboveAndBelowTheRail() {
        members.value = members.value.copy(players = listOf(member))
        open()
        row(member.deviceName).performScrollTo().press()
        for (label in listOf(R.string.player_seek_aria, R.string.player_volume_aria)) {
            val slider = compose.onNodeWithContentDescription(string(label))
            slider.performTouchInput { click(Offset(width * 0.75f, centerY - 21.dp.toPx())) }
            slider.performTouchInput { click(Offset(width * 0.25f, centerY + 21.dp.toPx())) }
        }
        compose.runOnIdle {
            assertEquals(4, sent.size)
            assertTrue(sent.take(2).all { it.second is FfiMemberAction.Seek })
            assertTrue(sent.drop(2).all { it.second is FfiMemberAction.Volume })
        }
    }

    @Test
    fun aDragPreviewsTheNewVolumeButCannotChangeTheNextSong() {
        members.value = members.value.copy(players = listOf(member))
        open()
        row(member.deviceName).performScrollTo().press()
        val slider = compose.onNodeWithContentDescription(string(R.string.player_volume_aria))
        slider.performTouchInput {
            down(percentOffset(0.4f, 0.5f))
            moveTo(percentOffset(0.7f, 0.5f))
            moveTo(percentOffset(0.9f, 0.5f))
        }
        compose.onNodeWithText("40%").assertDoesNotExist()
        compose.runOnIdle { assertTrue(sent.isEmpty()) }
        turn { members.value = members.value.copy(players = listOf(member.copy(session = "next"))) }
        slider.performTouchInput { up() }
        compose.runOnIdle { assertTrue(sent.isEmpty()) }
        compose.onNodeWithText("40%").assertIsDisplayed()
    }

    @Test
    fun aSharedPlayerComingAndGoingKeepsTheListenersDevicesInPlace() {
        val siblings = here.connectState!!.run { copy(devices = devices.take(2), snapshots = emptyMap()) }
        open(here.copy(connectState = siblings).known())
        val kitchen = row("Kitchen").getUnclippedBoundsInRoot()
        turn { members.value = members.value.copy(players = listOf(member)) }
        row(member.deviceName).assertIsDisplayed()
        assertEquals(kitchen, row("Kitchen").getUnclippedBoundsInRoot())
        turn { members.value = members.value.copy(players = emptyList()) }
        assertEquals(kitchen, row("Kitchen").getUnclippedBoundsInRoot())
    }

    @Test
    fun aBriefSongChangeKeepsOnlyTheSelectedGrantAndAnErrorDropsIt() {
        members.value = members.value.copy(players = listOf(member))
        open()
        row(member.deviceName).performScrollTo().press()
        compose.onNodeWithContentDescription("Next track").press()
        turn { members.value = members.value.copy(players = emptyList()) }
        compose.onNodeWithText(member.title).assertDoesNotExist()
        compose.onNodeWithText(member.owner, substring = true).assertDoesNotExist()
        compose.onNodeWithContentDescription("Next track").assertDoesNotExist()
        compose.mainClock.advanceTimeBy(2_100)
        val next = member.copy(title = "Ocean Lights", session = "next")
        turn { members.value = members.value.copy(players = listOf(next)) }
        compose.onNodeWithText(next.title).assertExists()
        compose.onNodeWithContentDescription("Pause").press()
        compose.runOnIdle { assertEquals("next" to FfiMemberAction.Pause, sent.last()) }
        turn { members.value = MemberRemoteState(unavailable = true) }
        compose.onNodeWithText(next.title).assertDoesNotExist()
        compose.onNodeWithText("Signal Path").assertExists()
        turn { members.value = MemberRemoteState(players = listOf(next), access = FfiMemberAccess("rev", emptyList())) }
        compose.onNodeWithText(next.title).assertDoesNotExist()
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun aSharedPlayerIsReachableOnAnIdleNarrowPhone() {
        members.value = members.value.copy(players = listOf(member))
        val alone = here.connectState!!.copy(devices = listOf(device("phone", "Pixel", FfiDevicePlatform.ANDROID)))
        open(here.copy(connectState = alone, playback = MediaPlaybackUiState()).known(), text = 2f)
        row(member.deviceName).performScrollTo().press()
        compose.saveScreen("devices-narrow-member-remote")
        val split = compose.brokenWords()
        compose.onNodeWithContentDescription(string(R.string.android_player_pause_cd)).performScrollTo().assertIsDisplayed()
        back()
        row(string(R.string.member_share)).performScrollTo().press()
        compose.saveScreen("devices-narrow-share")
        row(string(R.string.member_allow)).performScrollTo().assertIsDisplayed()
        compose.onNode(hasSetTextAction()).performScrollTo().assertIsDisplayed()
        val headings = listOf(string(R.string.member_remote), string(R.string.member_share))
        val broken = (split + compose.brokenWords()).filter { it.replace("/", "") in headings }
        assertTrue("Heading split inside a word: $broken", broken.isEmpty())
        val grant = FfiMemberGrant("live", "l", "Studio", "Alex")
        turn { members.value = members.value.copy(access = FfiMemberAccess("rev", listOf(grant))) }
        compose.onNodeWithContentDescription("${string(R.string.member_remove)} · Alex · Studio")
            .performScrollTo().assertIsDisplayed().assertHeightIsAtLeast(48.dp).press()
        compose.runOnIdle { assertEquals(listOf("revoke rev live"), asked) }
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w360dp-h420dp-xhdpi")
    fun sharingStaysInSightInHalfAScreenAtNormalTextSize() {
        open()
        val share = row(string(R.string.member_share)).assertIsDisplayed()
        val place = share.getUnclippedBoundsInRoot()
        row("Bedroom").performScrollTo()
        assertEquals(place, share.assertIsDisplayed().getUnclippedBoundsInRoot())
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w640dp-h320dp-land-xhdpi")
    fun sharingKeepsThePlayingDeviceVisibleInLandscape() {
        members.value = members.value.copy(players = listOf(member))
        val pair = here.connectState!!.run { copy(devices = devices.take(2)) }
        open(here.copy(connectState = pair).known(), text = 1.3f)
        fun checkDevice() {
            val device = compose.onNodeWithText("Pixel").assertIsDisplayed().fetchSemanticsNode()
            assertEquals(device.size.height.toFloat(), device.boundsInWindow.height, 1f)
        }
        checkDevice()
        row(member.deviceName).performScrollTo().assertIsDisplayed()
        row(string(R.string.member_share)).performScrollTo().assertIsDisplayed()
        checkDevice()
    }

    @Test
    fun oldServersKeepTheOriginalDevicesSheet() {
        members.value = MemberRemoteState(unsupported = true)
        open()
        compose.onNodeWithText(string(R.string.member_share)).assertDoesNotExist()
        row("Kitchen").press()
        compose.runOnIdle { assertEquals(listOf("move k null"), asked) }
    }

    @Test
    fun theCardSaysWhereTheMusicIsAndARowMovesItOrOnlyControls() {
        open()
        compose.saveScreen("devices-here")
        says("Playing on this phone")
        compose.onNodeWithText("Pixel").assertIsDisplayed()
        row("Nothing playing").assertHeightIsAtLeast(64.dp).press()
        row("Paused · Night Bus").assertHeightIsAtLeast(64.dp)
        row("Paused · Signal Path").assertHeightIsAtLeast(64.dp)
        compose.onNodeWithContentDescription("More for Kitchen").press()
        compose.onNodeWithText("Control without moving music").press()
        compose.runOnIdle { assertEquals(listOf("move k null", "control k"), asked) }
    }

    @Test
    fun aDeviceWithMusicOfItsOwnAsksWhichMusicPlays() {
        open()
        turn { question.value = MoveQuestion(MoveEnd("l", "Living room"), nightBus) }
        compose.saveScreen("devices-question")
        says("What should play there?")
        row("Moves there from this phone. Replaces Night Bus and its queue.").performScrollTo().press()
        row("Already there. This phone pauses and controls Living room.").performScrollTo().press()
        row("What should play there?").performScrollTo().press()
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
        row("Play here").assertHeightIsAtLeast(48.dp).press()
        row("Try again").assertHeightIsAtLeast(48.dp).press()
        compose.runOnIdle { assertEquals(listOf("stay", "again"), asked) }

        val gone = here.connectState!!.run { copy(devices = devices.filter { it.deviceId != "k" }) }
        turn { state.value = state.value.copy(connectState = gone) }
        compose.onNodeWithText("Try again").assertDoesNotExist()
        row("No longer online").assertIsNotEnabled()
        turn { state.value = state.value.copy(connectState = null) }
        row("Play here").assertIsEnabled()
        says("Devices can’t be reached")
    }

    @Test
    @Config(sdk = [34], qualifiers = "w390dp-h664dp-xhdpi")
    fun aDoubleTapOnALowRowOnlyOpensItsQuestion() {
        val more = here.connectState!!.run {
            copy(
                devices = devices + device("o", "Office") + device("s", "Studio"),
                snapshots = snapshots + ("s" to nightBus),
            )
        }
        open(here.copy(connectState = more).known())
        answers = { if (it == "s" && question.value == null) question.value = MoveQuestion(MoveEnd("s", "Studio"), nightBus) }
        row("Studio").performScrollTo()
        val finger = row("Studio").center()
        tap(finger, after = 501)
        tap(finger, after = 200)
        compose.runOnIdle { assertEquals(listOf("move s null"), asked) }
        answer("Replaces Night Bus").press()
        compose.runOnIdle { assertEquals(listOf("move s null", "move s s9"), asked) }
    }

    @Test
    fun aTapThatComesAfterAnotherRowCountsForNothingThatHasMovedThere() {
        open()
        answers = { if (it == "l" && question.value == null) question.value = MoveQuestion(MoveEnd("l", "Living room"), nightBus) }
        val below = row("Bedroom").center()
        tap(row("Living room").center(), after = 501)
        tap(below, after = 200)
        compose.runOnIdle { assertEquals(listOf("move l null"), asked) }
    }

    @Test
    fun aTapJustAfterTheAnswerDoesNotBringTheMusicBack() {
        open()
        val finger = row("Kitchen").center()
        tap(finger, after = 501)
        ShadowSystemClock.advanceBy(Duration.ofMillis(650))
        turn { state.value = here.controls("k") }
        assertEquals(finger, row("This phone").center())
        tap(finger, after = 50)
        compose.runOnIdle { assertEquals(listOf("move k null"), asked) }
        tap(finger, after = 501)
        compose.runOnIdle { assertEquals(listOf("move k null", "move phone null"), asked) }
    }

    @Test
    fun theQuestionStaysWhenItsDeviceLeavesUntilTheListenerClosesIt() {
        open()
        turn { question.value = MoveQuestion(MoveEnd("l", "Living room"), nightBus) }
        val place = row("Living room").getUnclippedBoundsInRoot()
        turn { state.value = here.copy(connectState = here.connectState!!.run { copy(devices = devices.filter { it.deviceId != "l" }) }) }
        compose.saveScreen("devices-question-gone")
        assertEquals(place, row("Living room").getUnclippedBoundsInRoot())
        row("No longer online").assertExists()
        listOf("Replaces Night Bus", "Already there.").forEach { answer(it).assertIsNotEnabled() }
        val (off, next) = answer("Already there.").center() to row("Kitchen").center()
        tap(off, after = 501)
        tap(next, after = 200)
        compose.runOnIdle { assertEquals("a press beside it counts as the last one", emptyList<String>(), asked) }
        row("Living room").press()
        compose.runOnIdle { assertEquals(listOf("close question"), asked) }
    }

    @Test
    fun withoutAConnectionTheRowsKeepTheirLastWordsAndTheReasonStandsAboveThem() {
        open()
        turn { question.value = MoveQuestion(MoveEnd("l", "Living room"), nightBus) }
        fun places() = listOf("Kitchen", "Living room", "Bedroom").map { row(it).getUnclippedBoundsInRoot() }
        val before = places()
        val label = compose.onNodeWithText("Move the music to").getUnclippedBoundsInRoot()
        for ((name, lost) in listOf(
            "looking" to here.copy(connectState = here.connectState!!.copy(connected = false), isConnectingConnectWs = true),
            "new-connection" to here.copy(connectState = here.connectState!!.copy(devices = emptyList())),
            "offline" to here.copy(config = here.config.copy(offlineOnly = true)),
            "cut-off" to here.copy(connectState = null),
        )) {
            turn { state.value = lost }
            compose.saveScreen("devices-$name")
            assertEquals(name, before, places())
            compose.onNodeWithText("No longer online").assertDoesNotExist()
            compose.onNodeWithText("Move the music to").assertDoesNotExist()
            says("What should play there?")
            row("Nothing playing").assertIsNotEnabled()
            row("Paused · Signal Path").assertIsNotEnabled()
            answer("Replaces Night Bus").assertIsNotEnabled()
        }
        val reason = compose.onNodeWithText("Devices can’t be reached").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertEquals("in the line of the label", label.top to label.bottom, reason.top to reason.bottom)
        compose.onNodeWithContentDescription("Reconnect").assertHeightIsAtLeast(48.dp).press()
        compose.runOnIdle { assertEquals(listOf("reconnect"), asked) }
        turn { state.value = here; question.value = null }
        says("Move the music to")
        row("Kitchen").assertIsEnabled()
    }

    @Test
    fun aDeviceThatHadLeftHasItsLastWordsAgainWhenThisPhoneIsCutOff() {
        open()
        val without = here.connectState!!.run {
            copy(devices = devices.filter { it.deviceId != "l" }, snapshots = snapshots - "l")
        }
        turn { state.value = here.copy(connectState = without) }
        row("No longer online").assertIsNotEnabled()
        turn { state.value = here.copy(connectState = null) }
        compose.saveScreen("devices-cut-off-after-leaving")
        compose.onNodeWithText("No longer online").assertDoesNotExist()
        row("Paused · Night Bus").assertIsNotEnabled()
        turn { state.value = here.copy(connectState = without) }
        row("No longer online").assertIsNotEnabled()
    }

    @Test
    fun noRowIsLitWhenDevicesOpensByTouch() {
        open()
        compose.saveScreen("devices-opened")
        for (name in listOf("Kitchen", "Living room", "Bedroom")) row(name).assertIsNotFocused()
        row("Kitchen").press()
        turn { move.value = move() }
        row("Kitchen").assertIsNotFocused()
    }

    @Test
    @OptIn(ExperimentalTestApi::class)
    fun theFocusStaysInTheListAfterAChoice() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        open()
        fun key(key: Key) {
            ShadowSystemClock.advanceBy(Duration.ofMillis(501))
            compose.onNode(isFocused(), useUnmergedTree = true).performKeyInput { pressKey(key) }
            compose.waitForIdle()
        }
        row("Kitchen").requestFocus()
        key(Key.Enter)
        compose.runOnIdle { assertEquals(listOf("move k null"), asked) }
        turn { move.value = move() }
        row("Kitchen").assertIsNotEnabled().assertIsFocused()
        turn { move.value = null; state.value = here.controls("k") }
        row("This phone").assertIsFocused()

        answers = { question.value = null; move.value = move(MoveEnd("l", "Living room"), MoveEnd("k", "Kitchen")) }
        turn { question.value = MoveQuestion(MoveEnd("l", "Living room"), nightBus) }
        answer("Replaces Night Bus").requestFocus()
        key(Key.Enter)
        row("Living room").assertIsNotEnabled().assertIsFocused()

        turn { move.value = move(MoveEnd("l", "Living room"), MoveEnd("k", "Kitchen"), moving = false) }
        row("Try again").requestFocus()
        key(Key.Enter)
        turn { move.value = move(MoveEnd("l", "Living room"), MoveEnd("k", "Kitchen")) }
        compose.onNode(isFocused() and hasAnyDescendant(hasText("Moving to Living room…")), useUnmergedTree = true).assertExists()

        turn { move.value = null }
        key(Key.DirectionDown)
        val chosen = compose.onNode(isFocused(), useUnmergedTree = true).fetchSemanticsNode().id
        val more = state.value.connectState!!.run { copy(devices = devices + device("o", "Office")) }
        turn { state.value = state.value.copy(connectState = more).known() }
        assertEquals("the listener has gone on", chosen, compose.onNode(isFocused(), useUnmergedTree = true).fetchSemanticsNode().id)
    }

    @Test
    fun aDeviceThatWasAwayFromTheStartGetsItsRowWhenItsControlEnds() {
        val without = here.connectState!!.run { copy(devices = devices.filter { it.deviceId != "k" }) }
        open(here.controls("k").run { copy(awayDevice = controlledDevice!!.copy(snapshot = signalPath), connectState = without) })
        says("Reconnecting to Kitchen…")
        val (place, next) = row("This phone").getUnclippedBoundsInRoot() to row("Living room").getUnclippedBoundsInRoot()
        turn { state.value = here.copy(connectState = without) }
        assertEquals(place, row("Kitchen").getUnclippedBoundsInRoot())
        assertEquals(next, row("Living room").getUnclippedBoundsInRoot())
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
        row("This phone").press()
        compose.onNodeWithContentDescription("More for This phone").press()
        compose.onNodeWithText("Stop controlling Kitchen").press()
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
        row("This phone").press()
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
            row("This phone").press()
            compose.onNodeWithContentDescription("More for This phone").press()
            compose.onNodeWithText("Stop controlling Kitchen").press()
            compose.runOnIdle { assertEquals(what, listOf("move phone null", "control null"), asked) }
        }
    }

    @Test
    fun withoutAnotherDeviceItSaysWhy() {
        val alone = here.connectState!!.copy(devices = listOf(device("phone", "Pixel", FfiDevicePlatform.ANDROID)))
        open(here.copy(connectState = alone).known())
        compose.saveScreen("devices-none")
        says("No other device is online")
        turn { state.value = here.copy(connectState = null, isConnectingConnectWs = true, knownDevices = emptyList()) }
        says("Looking for devices…")
        turn { state.value = here.copy(connectState = null, knownDevices = emptyList()) }
        compose.saveScreen("devices-unreachable")
        says("Devices can’t be reached")
        says("Your music keeps playing here.")
        row("Reconnect").assertHeightIsAtLeast(48.dp).press()
        turn { state.value = here.copy(config = here.config.copy(offlineOnly = true)) }
        says("Offline only")
        row("Go online").assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("Kitchen").assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf("reconnect", "go online"), asked) }
    }

    @Test
    fun thePhoneGetsAnotherNameInItsOwnLine() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        open()
        compose.onNodeWithContentDescription("Rename this device").press()
        val field = compose.onNode(hasSetTextAction())
        compose.saveScreen("devices-rename")
        field.performTextReplacement(" ")
        compose.onNodeWithContentDescription("Save device name").assertIsNotEnabled()
        field.performTextReplacement(" Garden phone ")
        compose.onNodeWithContentDescription("Save device name").press()
        field.assertDoesNotExist()
        compose.onNodeWithContentDescription("Rename this device").assertIsFocused()
        compose.onNodeWithContentDescription("Rename this device").press()
        compose.onNodeWithContentDescription("Cancel rename").press()
        compose.onNodeWithContentDescription("Rename this device").press()
        back()
        field.assertDoesNotExist()
        assertEquals("the name first", 0, closed)
        back()
        assertEquals(1, closed)
        compose.runOnIdle { assertEquals(listOf("name Garden phone"), asked) }
    }

    @Test
    fun aPressOnADeviceEndsTheRenaming() {
        open()
        compose.onNodeWithContentDescription("Rename this device").press()
        row("Kitchen").press()
        compose.onNode(hasSetTextAction()).assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf("move k null"), asked) }
    }

    @Test
    fun theRowSaysWhetherItsQuestionIsOpen() {
        open()
        fun does(action: SemanticsPropertyKey<*>) = SemanticsMatcher.keyIsDefined(action)
        row("Living room").assert(does(SemanticsActions.Expand)).assert(!does(SemanticsActions.Collapse))
        row("Kitchen").assert(!does(SemanticsActions.Expand)).assert(!does(SemanticsActions.Collapse))
        row("Living room").performSemanticsAction(SemanticsActions.Expand)
        turn { question.value = MoveQuestion(MoveEnd("l", "Living room"), nightBus) }
        row("Living room").assert(does(SemanticsActions.Collapse)).assert(!does(SemanticsActions.Expand))
        row("Living room").performSemanticsAction(SemanticsActions.Collapse)
        compose.runOnIdle { assertEquals(listOf("move l null", "close question"), asked) }
    }

    @Test
    fun twoDevicesOfOneNameKeepTheirNumbers() {
        fun with(vararg devices: FfiConnectDevice) = here.connectState!!.copy(devices = devices.toList())
        val (one, two) = device("k", "Kitchen") to device("k2", "Kitchen")
        open(here.copy(connectState = with(one, two)).known().copy(connectState = with(two, one)))
        row("Kitchen").press()
        row("Kitchen (2)").press()
        turn { state.value = state.value.copy(connectState = with(two)) }
        ShadowSystemClock.advanceBy(Duration.ofMillis(501))
        row("Kitchen (2)").press()
        compose.runOnIdle { assertEquals(listOf("move k null", "move k2 null", "move k2 null"), asked) }
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theNumberOfALongNameCanBeRead() = checkTheNumber(1f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theNumberOfALongNameCanBeReadInLargeText() = checkTheNumber(2f)

    private fun checkTheNumber(text: Float) {
        val long = "Samsung Internet on Android"
        val devices = listOf(device("a", long), device("b", long), device("c", "Kitchen"))
        open(here.copy(connectState = here.connectState!!.copy(devices = devices)).known(), text = text)
        row(long).assertExists()
        val row = row("$long (2)").performScrollTo().getUnclippedBoundsInRoot()
        compose.saveScreen("devices-long-names-$text")
        val number = compose.onNode(hasText(" (2)"), useUnmergedTree = true)
        val drawn = mutableListOf<TextLayoutResult>()
        number.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(drawn) }
        val line = drawn.single()
        val measured = "${line.lineCount} line to ${line.getLineRight(0)} in ${line.size}"
        // hasVisualOverflow is also true for a short text in a wide row.
        assertTrue(measured, line.lineCount == 1 && line.getLineRight(0) <= line.size.width)
        assertTrue(number.getUnclippedBoundsInRoot().right <= row.right - 36.dp)
    }

    @Test
    fun nothingMovesWhileTheMusicDoes() = checkNothingMoves("plain", 1f)

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun nothingMovesOnANarrowPhoneInGerman() = checkNothingMoves("small-de", 1f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingMovesOnANarrowPhoneWithLargeText() = checkNothingMoves("narrow-en", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun nothingMovesInGerman() = checkNothingMoves("narrow-de", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun nothingMovesInRussian() = checkNothingMoves("narrow-ru", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "es-w320dp-h640dp-xhdpi")
    fun nothingMovesInSpanish() = checkNothingMoves("narrow-es", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "fr-w320dp-h640dp-xhdpi")
    fun nothingMovesInFrench() = checkNothingMoves("narrow-fr", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w640dp-h320dp-land-xhdpi")
    fun nothingMovesInLandscape() = checkNothingMoves("land-en", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "de-w640dp-h320dp-land-xhdpi")
    fun nothingMovesInLandscapeInGerman() = checkNothingMoves("land-de", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "ru-w640dp-h320dp-land-xhdpi")
    fun nothingMovesInLandscapeInRussian() = checkNothingMoves("land-ru", 2f)

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun aLongNameOfOneWordCanBeReadInLargeText() = checkLongName("Wohnzimmerlautsprecher", least = 20.dp)

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun aLongNameOfManyWordsCanBeReadInLargeText() = checkLongName("Samsung Internet on Android", least = 26.dp)

    @Test
    @Config(sdk = [34], qualifiers = "ru-w640dp-h320dp-land-xhdpi")
    fun aLongNameCanBeReadInLandscape() = checkLongName("Samsung Internet on Android", least = 24.dp)

    /** [least] is the height of the letters that someone with large text still gets. */
    private fun checkLongName(name: String, least: Dp) {
        val named = here.connectState!!.run { copy(devices = devices.map { if (it.deviceId == "l") it.copy(name = name) else it }) }
        val phone = here.copy(connectState = named).known()
        val locale = RuntimeEnvironment.getApplication().resources.configuration.run { "${locales[0].language}-${if (screenWidthDp > 600) "land" else "narrow"}" }
        open(phone, text = 2f)
        val rows = row("Kitchen").getUnclippedBoundsInRoot().top
        turn { move.value = move(from = MoveEnd("l", name), moving = false); state.value = phone.controls("l") }
        compose.saveScreen("devices-long-$locale-${name.take(4)}")
        assertEquals("the list stays", rows, row("Kitchen").getUnclippedBoundsInRoot().top)
        val stay = string(R.string.player_devices_play_on, shortName(name))
        for (action in listOf(stay, string(R.string.player_devices_try_again))) {
            row(action).performScrollTo()
            assertEquals(emptyList<String>(), cutIn(action))
        }
        val letters = with(compose.density) { layoutOf(row(stay).fetchSemanticsNode()).layoutInput.style.fontSize.toDp() }
        assertTrue("The letters are $letters high", letters >= least)
    }

    /** "iPad mini im Flur links" has more letters, but the other name takes more lines. */
    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theListStaysWhicheverNameNeedsTheMostRoom() {
        val names = mapOf("l" to "Fernseher Schlafzimmer", "b" to "iPad mini im Flur links")
        val named = here.connectState!!.run { copy(devices = devices.map { it.copy(name = names[it.deviceId] ?: it.name) }) }
        val phone = here.copy(connectState = named).known()
        open(phone, text = 2f)
        fun top() = row("Kitchen").getUnclippedBoundsInRoot().top
        val before = top()
        for ((id, name) in names) {
            turn { move.value = move(from = MoveEnd(id, name), moving = false); state.value = phone.controls(id) }
            assertEquals(name, before, top())
            val connected = state.value
            val away = connected.controlledDevice?.copy(snapshot = connected.connectState?.snapshots?.get(id))
            turn { state.value = connected.copy(awayDevice = away, connectState = null) }
            assertEquals("$name, without a connection", before, top())
            turn { state.value = connected }
        }
    }

    /** What keeps the listener from reading the button with these [words] where it stands. */
    private fun cutIn(words: String): List<String> {
        val button = row(words).fetchSemanticsNode()
        val (seen, all) = button.boundsInWindow.height to button.size.height
        val text = layoutOf(button)
        val split = (0 until text.lineCount - 1).map { text.getLineEnd(it) }.filter { !words[it - 1].isWhitespace() && words[it - 1] != '-' }
        return buildList {
            if (seen < all - 1) add("$words: $seen of $all px in sight")
            split.forEach { add(words.substring(0, it) + "/" + words.substring(it)) }
            if (text.getLineEnd(text.lineCount - 1, visibleEnd = true) < words.length) add("$words: has no end")
        }
    }

    /** The title, the end of the card and the rows below it stay where they were. */
    private fun checkNothingMoves(case: String, text: Float) {
        open(text = text)
        fun heading(id: Int) = compose.onNode(hasText(string(id)) and SemanticsMatcher.keyIsDefined(SemanticsProperties.Heading))
        // The device that plays has no row, so the one below it stands for the list.
        fun places(row: String = "Living room") = heading(R.string.player_devices_title).getUnclippedBoundsInRoot().top to
            row(row).getUnclippedBoundsInRoot().top
        val before = places()
        val beforeThere = places("Kitchen")
        val label = heading(R.string.player_devices_move_to).getUnclippedBoundsInRoot()
        compose.saveScreen("devices-$case-here")
        turn { state.value = here.copy(playback = here.playback.copy(castAvailable = true)) }
        if (case == "plain") says("Google Cast") else compose.onNodeWithContentDescription("Google Cast").assertIsDisplayed()
        // The title gets smaller beside the icon, and its middle can land half a dp away.
        val (title, list) = places()
        assertEquals("while Cast becomes available", before.first.value, title.value, 0.5f)
        assertEquals("while Cast becomes available", before.second, list)
        compose.saveScreen("devices-$case-cast")
        turn { state.value = here }
        compose.onNodeWithContentDescription(string(R.string.player_connect_rename_aria)).press()
        compose.onNode(hasSetTextAction()).assertIsDisplayed()
        compose.saveScreen("devices-$case-rename")
        assertEquals("while it gets another name", before, places())
        compose.onNodeWithContentDescription(string(R.string.player_connect_cancel_rename_aria)).press()
        assertEquals(before, places())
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
        val again = string(R.string.player_devices_try_again)
        fun top(words: String) = row(words).getUnclippedBoundsInRoot().top
        val wrong = mutableListOf<String>()
        fun checkActions(name: String, first: String) {
            compose.saveScreen("devices-$case-$name")
            if (places("Kitchen") != beforeThere) wrong += "$name: ${places("Kitchen")} and not $beforeThere"
            if (text == 1f) assertEquals("beside each other", top(first), top(again))
            wrong += cutIn(first) + cutIn(again)
            listOf(first, again).forEach { words ->
                val button = row(words).getUnclippedBoundsInRoot()
                assertTrue("$button ends with the label $label", button.bottom <= label.bottom + 9.dp)
            }
            val (connected, top) = state.value to top(first)
            val away = connected.controlledDevice?.copy(snapshot = connected.connectState?.snapshots?.get("l"))
            for (looking in listOf(true, false)) {
                turn { state.value = connected.copy(awayDevice = away, connectState = null, isConnectingConnectWs = looking) }
                compose.saveScreen("devices-$case-$name-${if (looking) "looking" else "cut-off"}")
                val (now, nowTop) = places("Kitchen") to top(first)
                if (now != beforeThere || nowTop != top) {
                    wrong += "$name, without a connection, looking $looking: $now, $nowTop and not $beforeThere, $top"
                }
            }
            turn { state.value = connected }
        }
        turn { move.value = move(from = MoveEnd("l", "Living room"), moving = false); state.value = paused.controls("l") }
        checkActions("stay", string(R.string.player_devices_play_on, "Living room"))
        turn { move.value = move(moving = false); state.value = paused }
        checkActions("play-here", string(R.string.player_play_here))
        assertEquals("Both actions stay and can be read where they are", emptyList<String>(), wrong)
    }
}
