package org.soulbeet.app.ui

import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.AppUiState
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.ConnectDevicesSheet
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.MediaPlaybackUiState

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp")
class ConnectDevicesSheetTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun tappingThePhoneReturnsToItsQueueAndOnlyPlayHereRequestsATransfer() {
        val phone = FfiConnectDevice("phone", "Pixel", FfiDevicePlatform.ANDROID, false, 1L, null)
        val web = FfiConnectDevice("web", "Studio PC", FfiDevicePlatform.WEB, true, 1L, null)
        val state = AppUiState(
            config = PersistedAppConfig(deviceId = phone.deviceId),
            playback = MediaPlaybackUiState(currentTrackId = "local", title = "Phone song"),
            connectState = FfiConnectState(true, listOf(phone, web), web.deviceId, emptyMap()),
            controlledDeviceId = web.deviceId,
        )
        val actions = mutableListOf<String>()
        compose.setContent {
            SoulbeetTheme {
                ConnectDevicesSheet(
                    state = state,
                    onDismiss = {},
                    onReconnect = {},
                    onControlRemote = { actions.add(it) },
                    onUseLocal = { actions.add("local") },
                    onClaimActive = { actions.add("claim") },
                    onTransferTo = { actions.add("transfer") },
                    onRenameDevice = {},
                )
            }
        }
        compose.onNodeWithText("Pixel").performScrollTo().performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithText("Use local").performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithText("Play here").performScrollTo().performSemanticsAction(SemanticsActions.OnClick)
        compose.onNodeWithText("Studio PC").performScrollTo().performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(listOf("local", "local", "claim", "web"), actions)
    }

    @Test
    fun aWayBackIsThereInEveryStateWhileAnotherDeviceIsControlled() {
        val phone = FfiConnectDevice("phone", "Pixel", FfiDevicePlatform.ANDROID, true, 1L, null)
        val tv = FfiConnectDevice("tv", "Living room", FfiDevicePlatform.ANDROID, false, 1L, null)
        val controlling = AppUiState(
            config = PersistedAppConfig(deviceId = phone.deviceId),
            connectState = FfiConnectState(true, listOf(phone, tv), phone.deviceId, emptyMap()),
            controlledDeviceId = tv.deviceId,
        )
        val away = controlling.copy(awayDevice = tv)
        val states = linkedMapOf(
            "the TV is here" to controlling,
            "the TV is gone" to away.copy(connectState = FfiConnectState(true, listOf(phone), phone.deviceId, emptyMap())),
            "an empty list" to away.copy(connectState = FfiConnectState(true, emptyList(), null, emptyMap())),
            "no connection" to away.copy(connectState = null),
            "connecting" to away.copy(connectState = null, isConnectingConnectWs = true),
        )
        val shown = mutableStateOf(controlling)
        val actions = mutableListOf<String>()
        compose.setContent {
            SoulbeetTheme {
                ConnectDevicesSheet(
                    state = shown.value,
                    onDismiss = {},
                    onReconnect = {},
                    onControlRemote = {},
                    onUseLocal = { actions.add("local") },
                    onClaimActive = { actions.add("claim") },
                    onTransferTo = {},
                    onRenameDevice = {},
                )
            }
        }
        for ((what, state) in states) {
            shown.value = state
            compose.waitForIdle()
            actions.clear()
            compose.onNodeWithText("Use local").performSemanticsAction(SemanticsActions.OnClick)
            compose.onNodeWithText("Play on this phone").performSemanticsAction(SemanticsActions.OnClick)
            assertEquals(what, listOf("local", "claim"), actions)
        }
        shown.value = controlling.copy(controlledDeviceId = null, connectState = null)
        compose.waitForIdle()
        compose.onNodeWithText("Use local").assertDoesNotExist()
    }
}
