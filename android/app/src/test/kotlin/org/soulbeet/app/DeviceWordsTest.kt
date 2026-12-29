package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.media.MediaPlaybackUiState

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class DeviceWordsTest {
    private val res = ApplicationProvider.getApplicationContext<Application>().resources
    private val known = KnownDevices()

    private fun device(id: String, name: String) = FfiConnectDevice(id, name, FfiDevicePlatform.WEB, false, 1L, null)

    private fun room(vararg devices: FfiConnectDevice) = FfiConnectState(true, devices.toList(), null, emptyMap())

    private fun labels(vararg devices: FfiConnectDevice) = known.meet(room(*devices), "phone").map { it.label }

    @Test
    fun aNumberStaysWithItsDevice() {
        val (one, two) = device("k", "Kitchen") to device("k2", " kitchen ")
        assertEquals(listOf("Kitchen", "kitchen (2)"), labels(device("phone", "Kitchen"), one, two))
        assertEquals("the first one left", listOf("Kitchen", "kitchen (2)"), labels(two))
        assertEquals("the phone is alone", listOf("Kitchen", "kitchen (2)"), known.meet(null, "phone").map { it.label })
        assertEquals("the first one has another name", listOf("Office", "kitchen (2)"), labels(device("k", "Office"), two))
        assertEquals(listOf("Office", "kitchen (2)", "Kitchen (3)"), labels(device("k3", "Kitchen")))
        known.forget()
        assertEquals(listOf("kitchen"), labels(two))
    }

    @Test
    fun aNameThatIsAloneHasNoNumber() {
        assertEquals(listOf("kitchen"), labels(device("k", "kitchen")))
        assertEquals(listOf("Kitchen"), labels(device("k", "Kitchen")))
        assertEquals(listOf("Attic"), labels(device("k", "Attic")))
        assertEquals("it has its old name again", listOf("Kitchen"), labels(device("k", "Kitchen")))
    }

    @Test
    fun aLongNameIsCutBeforeItsNumber() {
        assertEquals("Samsung Internet on And…", shortName("Samsung Internet on Android"))
        assertEquals("Samsung Internet on… (2)", shortName("Samsung Internet on Android (2)"))
        assertEquals("Samsung Internet on And…", shortName("Samsung Internet on Android (000000000000000000000001)"))
        assertEquals("Kitchen (12)", shortName(" Kitchen (12) "))
        assertEquals("Kit… (2)", shortName("Kitchen (2)", 8))
    }

    @Test
    fun aDeviceThatLeavesKeepsItsNumberInTheLineAboveThePlayer() {
        val both = room(device("k", "Kitchen"), device("k2", "Kitchen"))
        val there = AppUiState(
            config = PersistedAppConfig(deviceId = "phone", deviceName = "Pixel"),
            connectState = both, knownDevices = known.meet(both, "phone"), controlledDeviceId = "k2",
        )
        fun AppUiState.says() = checkNotNull(musicPlace(res, null).alone)
        assertEquals("a device without a song has nothing to pause", "Nothing playing on Kitchen (2)", there.says())
        val gone = room(device("k", "Kitchen"))
        val away = there.copy(connectState = gone, knownDevices = known.meet(gone, "phone"), awayDevice = there.controlledDevice)
        assertEquals("Reconnecting to Kitchen (2)…", away.says())
    }

    @Test
    fun theNotificationNamesADeviceWithoutASong() {
        val live = ControlledPlayer.Live(0.5f, { 0L }) {}
        val nothing = MediaPlaybackUiState(sourceLabel = "Kitchen", isRemoteControlling = true)
        fun shows(playback: MediaPlaybackUiState) =
            checkNotNull(ControlledPlayer("k", playback, {}, {}, { _, _ -> }, live = live).inNotification(res) {})
        assertEquals("Nothing playing on Kitchen", shows(nothing).song.title)
        assertEquals("", shows(nothing).line)
        val paused = shows(nothing.copy(currentTrackId = "a", title = "Low Water", artist = "Static Harbor"))
        assertEquals("Low Water" to "Paused on Kitchen · Static Harbor", paused.song.title to paused.line)
    }
}
