package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import android.os.Looper
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.FakeClipPhone
import org.soulbeet.app.MainActivity
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.clipAnswer
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiClipReport.READY
import org.soulbeet.core.FfiClipReport.SOUNDING
import org.soulbeet.core.FfiRowClip
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.SoulbeetMediaLibraryService

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class ClipsActivityTest {
    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
        override suspend fun findClips(ask: FfiClipAsk) = clipAnswer(ask.keys)
    }

    @Before
    fun setUp() {
        SoulbeetCoreProvider.clear()
        shadowOf(app).declareComponentUnbindable(ComponentName(app, SoulbeetMediaLibraryService::class.java))
    }

    @After
    fun tearDown() = SoulbeetCoreProvider.clear()

    private fun waitUntil(done: () -> Boolean) {
        val end = System.nanoTime() + 10_000_000_000
        while (!done()) {
            assertTrue("waited in vain", System.nanoTime() < end)
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(20))
            Thread.sleep(5)
        }
    }

    @Test
    fun turningThePhoneKeepsAPreviewAndPuttingTheAppAwayEndsIt() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            lateinit var vm: MainViewModel
            scenario.onActivity { vm = ViewModelProvider(it)[MainViewModel::class.java] }
            val phone = FakeClipPhone().apply { isUnderWay = true }
            vm.coreClientProvider = { core }
            vm.clipSound = { phone }
            vm.clipMusic = phone
            waitUntil { !vm.uiState.value.isBooting }
            vm.clips.show(1L)
            vm.clips.list(1L, null, true, setOf("a"))
            vm.clips.see(1L, listOf("a"))
            waitUntil { vm.clips.ui.value.rows[1L]?.get("a")?.state == FfiRowClip.READY }
            vm.clips.tap(1L, "a")
            phone.says(1, READY, SOUNDING)

            scenario.recreate()
            assertEquals("a", vm.clips.ui.value.live?.key)
            scenario.moveToState(Lifecycle.State.CREATED)
            assertNull(vm.clips.ui.value.live)
            assertEquals(listOf("start 1", "hold", "sound 1", "stop 1", "go on"), phone.told)
        }
    }
}
