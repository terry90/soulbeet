package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.viewModelScope
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.job
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.IncomingRoute
import org.soulbeet.app.data.LinkPhase
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketException
import java.util.concurrent.ConcurrentLinkedQueue
import kotlin.concurrent.thread

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en")
class LinkDeviceViewModelTest {
    private val testDispatcher = StandardTestDispatcher()
    private val socket = ServerSocket(0, 50, InetAddress.getLoopbackAddress())

    /** Path and body of every request about codes, in order. */
    private val asked = ConcurrentLinkedQueue<String>()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
        SoulbeetCoreProvider.clear()
        thread(isDaemon = true) {
            try {
                while (true) answer(socket.accept())
            } catch (_: SocketException) {
                // Closed after the test.
            }
        }
    }

    @After
    fun tearDown() {
        socket.close()
        SoulbeetCoreProvider.clear()
        Dispatchers.resetMain()
    }

    private fun answer(client: Socket) = client.use {
        val input = it.getInputStream().bufferedReader()
        val path = input.readLine().orEmpty().split(' ').getOrElse(1) { "" }
        val length = generateSequence { input.readLine()?.takeIf(String::isNotEmpty) }.toList()
            .firstOrNull { line -> line.startsWith("Content-Length:", ignoreCase = true) }
            ?.substringAfter(':')?.trim()?.toInt() ?: 0
        val sent = String(CharArray(length) { input.read().toChar() })
        if ("/pairing/" in path) asked += "${path.substringAfter("/pairing/")} $sent"
        val body = when (path.substringAfterLast('/').substringBefore('?')) {
            "create" -> """{"pairing_id":"pair-1","server_url":"$HOME","qr_uri":"","qr_svg":"",
                "manual_code":"0000-0000","expires_at":0,"ttl_secs":90,"is_cleartext_public_http":false}"""
            "status" -> """{"state":"pending"}"""
            else -> "null"
        }
        it.getOutputStream().write(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n$body"
                .toByteArray(),
        )
    }

    /** An open code would keep the test running for ever, because its clock stands still. */
    private fun test(body: suspend TestScope.(MainViewModel) -> Unit) = runTest(testDispatcher) {
        val vm = signedIn()
        try {
            body(vm)
        } finally {
            vm.closeLinkDevice()
            // Its work on real threads would still come back to a main thread that is taken away.
            vm.viewModelScope.coroutineContext.job.cancelAndJoin()
        }
    }

    private suspend fun signedIn(): MainViewModel {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = MainViewModel(app)
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        // The startup snapshot runs on real Dispatchers.IO, outside the test scheduler.
        vm.uiState.first { !it.isBooting }
        // The stored settings arrive once more after the start and would take the session away again.
        val isOled = !vm.uiState.value.config.oledMode
        AppPreferencesStore(app).setOledMode(isOled)
        vm.uiState.first { it.config.oledMode == isOled }
        vm.updateUiStateForTest {
            it.copy(
                config = PersistedAppConfig(
                    serverUrl = "http://127.0.0.1:${socket.localPort}",
                    authKind = StoredAuthKind.BEARER,
                    authToken = "session",
                    username = "alice",
                ),
            )
        }
        return vm
    }

    /** The requests run on real threads, so this waits in real time. */
    private fun TestScope.waitFor(what: String, isThere: () -> Boolean) {
        val until = System.nanoTime() + 10_000_000_000
        while (!isThere()) {
            assertTrue("$what, asked: $asked", System.nanoTime() < until)
            Thread.sleep(10)
            runCurrent()
        }
    }

    @Test
    fun aCodeEndsWhenThisPhoneIsDisconnected() = test { vm ->
        vm.openLinkDevice()
        waitFor("a code") { vm.linkDeviceState.value?.view?.phase == LinkPhase.Live }
        vm.disconnectSession()
        assertNull(vm.linkDeviceState.value)
        waitFor("its end") { """revoke {"pairing_id":"pair-1"}""" in asked }
        // What is still being stored when a test ends locks the settings for the next one.
        vm.disconnectSessionJob?.join()
    }

    @Test
    fun twoTapsOnTheRowAskForOneCode() = test { vm ->
        vm.openLinkDevice()
        vm.openLinkDevice()
        waitFor("a code") { vm.linkDeviceState.value?.view?.phase == LinkPhase.Live }
        assertEquals(listOf("create {}"), asked.filter { it.startsWith("create") })
    }

    @Test
    fun aPairingLinkWaitsUntilThePhoneIsDisconnectedAndSignsIn() = test { vm ->
        val notice = async(start = CoroutineStart.UNDISPATCHED) { vm.uiState.first { it.notice != null }.notice }
        vm.disconnectSession()
        val home = "http%3A%2F%2F127.0.0.1%3A${socket.localPort}"
        vm.handleIncomingRoute(IncomingRoute.DevicePairingUri("soulbeet://pair?v=1&s=$home&t=SAMPLE-CODE-FOR-TESTS-ONLY-NOT-A-REAL-ONE"))
        // Moves the clock of the test, which disconnecting waits for.
        vm.disconnectSessionJob!!.join()
        waitFor("the code to be used") { asked.any { it.startsWith("redeem") } }
        assertTrue(vm.uiState.value.config.username.isEmpty())
        assertFalse(notice.isCompleted)
        notice.cancel()
    }

    @Test
    fun aPairingLinkThatOpensTheAppSaysSoOnceTheAppIsDrawn() = test { vm ->
        // There is no key store here to encrypt with.
        val store = AppPreferencesStore(ApplicationProvider.getApplicationContext<Application>(), { it }, { it })
        store.saveSession("http://127.0.0.1:${socket.localPort}", StoredAuthKind.BEARER, "session", "bob")
        try {
            vm.uiState.first { it.config.username == "bob" }
            vm.updateUiStateForTest { it.copy(isBooting = true) }
            val shown = async(start = CoroutineStart.UNDISPATCHED) { vm.uiState.first { it.notice != null } }
            vm.handleIncomingRoute(IncomingRoute.DevicePairingUri("soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=sample"))
            // It is read again on real threads.
            repeat(30) {
                Thread.sleep(10)
                runCurrent()
            }
            assertFalse("said while only the logo is drawn", shown.isCompleted)
            vm.updateUiStateForTest { it.copy(isBooting = false) }
            assertTrue(shown.await().notice!!.isError)
        } finally {
            store.clearSession()
        }
    }

    @Test
    fun aPairingLinkOnAPhoneThatIsSignedInSaysSo() = test { vm ->
        // The notice goes away again at once on a clock that stands still.
        val notice = async(start = CoroutineStart.UNDISPATCHED) { vm.uiState.first { it.notice != null }.notice }
        vm.handleIncomingRoute(IncomingRoute.DevicePairingUri("soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=sample"))
        assertEquals(
            "You are already signed in as alice. To use a code, disconnect from the server first.",
            notice.await()?.message,
        )
        assertTrue(asked.isEmpty())
    }

    private companion object {
        const val HOME = "https://music.example.com"
    }
}
