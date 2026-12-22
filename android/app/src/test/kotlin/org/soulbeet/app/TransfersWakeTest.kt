package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Context
import android.net.ConnectivityManager
import android.os.Binder
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowNetwork
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class TransfersWakeTest {
    private val dispatcher = StandardTestDispatcher()
    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val signedIn = PersistedAppConfig(
        serverUrl = "https://soulbeet.example", authKind = StoredAuthKind.COOKIE, authToken = "tok",
        username = "listener", deviceId = "dev-1", deviceName = "Pixel",
    )

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

    @After
    fun tearDown() = Dispatchers.resetMain()

    private var asked = 0
    private var isOffline = false
    private var answer = CompletableDeferred(Unit)
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        override fun isOfflineOnly() = isOffline
        override suspend fun connectTransfersWs() {
            asked += 1
            answer.await()
        }
        override suspend fun transferSnapshot() = FfiTransferSnapshot(
            connected = true, freshness = FfiFreshness.LIVE, items = emptyList(), groups = emptyList(),
            history = emptyList(), activeCount = 0u, needsAttentionCount = 0u,
        )
    }

    private fun networkComes() {
        val networks = app.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        shadowOf(networks).networkCallbacks.toList().forEach { it.onAvailable(ShadowNetwork.newInstance(7)) }
    }

    @Test
    fun anotherNetworkAsksForTheListAtOnce() = runTest(dispatcher) {
        val job = Job()
        val controller = SoulbeetConnectController(app, CoroutineScope(dispatcher + job), MediaControllerBridge(app))
        controller.attachCore(core)
        networkComes()
        advanceUntilIdle()
        assertEquals("nobody asked for a list yet", 0, asked)

        // The attempt over the network before still hangs.
        answer = CompletableDeferred()
        controller.launchTransfersWsDial(core, signedIn)
        advanceUntilIdle()
        assertEquals(1, asked)
        networkComes()
        advanceUntilIdle()
        assertEquals(2, asked)

        // So does a return to the app, which the core remembers until that attempt is over.
        controller.launchTransfersWsDial(core, signedIn)
        advanceUntilIdle()
        assertEquals(3, asked)
        answer.complete(Unit)
        advanceUntilIdle()

        isOffline = true
        networkComes()
        advanceUntilIdle()
        assertEquals(3, asked)

        isOffline = false
        controller.detachAndDisconnect(core)
        networkComes()
        advanceUntilIdle()
        assertEquals("signed out", 3, asked)
        job.cancel()
    }

    @Test
    fun offlineOnlySaysWhyDevicesDoNotConnectInTheLanguageOfTheApp() {
        // The model binds to the player, which is not part of this test.
        shadowOf(app).setComponentNameAndServiceForBindService(ComponentName("another.app", "Service"), Binder())
        val said = listOf("en", "de", "ru", "fr", "es").map { language ->
            RuntimeEnvironment.setQualifiers("$language-w390dp-h844dp")
            val vm = MainViewModel(app)
            vm.updateUiStateForTest { it.copy(config = signedIn.copy(offlineOnly = true)) }
            vm.reconnectConnect(force = true)
            assertEquals(app.getString(R.string.android_connect_offline_msg), vm.uiState.value.notice?.message)
            vm.uiState.value.notice?.message
        }
        assertEquals(5, said.toSet().size)
    }
}
