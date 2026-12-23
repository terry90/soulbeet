package org.soulbeet.app

import android.app.Application
import androidx.appcompat.app.AppCompatDelegate
import androidx.core.os.LocaleListCompat
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.SoulbeetMediaRepository
import java.util.Locale

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class LocaleSyncViewModelTest {

    private val testDispatcher = StandardTestDispatcher()
    private lateinit var originalDefaultLocale: Locale

    @Before
    fun setUp() {
        originalDefaultLocale = Locale.getDefault()
        Locale.setDefault(Locale.US)
        Dispatchers.setMain(testDispatcher)
        SoulbeetCoreProvider.clear()
        val app = ApplicationProvider.getApplicationContext<Application>()
        LocalizedContext.writeSavedLocaleTag(app, null)
    }

    @After
    fun tearDown() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        runBlocking {
            AppPreferencesStore(app).setLocalePreference(null)
        }
        LocalizedContext.writeSavedLocaleTag(app, null)
        AppCompatDelegate.setApplicationLocales(LocaleListCompat.getEmptyLocaleList())
        SoulbeetCoreProvider.clear()
        Locale.setDefault(originalDefaultLocale)
        Dispatchers.resetMain()
    }

    private suspend fun newViewModel(): Pair<MainViewModel, ConnectRemoteControlTest.StubCoreClient> {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = MainViewModel(app)
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        // The startup snapshot runs on real Dispatchers.IO, outside the test scheduler.
        vm.uiState.first { !it.isBooting }
        return vm to core
    }

    private fun bootstrap(locale: String?, isAdmin: Boolean = false): FfiClientBootstrap =
        FfiClientBootstrap(
            userId = "user-1",
            username = "alice",
            isAdmin = isAdmin,
            navidrome = null,
            promoteThreshold = 3u,
            autoDeleteEnabled = false,
            discoveryEnabled = false,
            scrobbleDiscoveryPreviews = null,
            scrobbleDiscoveryGeneration = null,
            locale = locale,
        )

    @Test
    fun syncActiveLocaleToCoreResolvesSavedTagOrSystemDefault() = runTest(testDispatcher) {
        val (vm, core) = newViewModel()
        advanceUntilIdle()

        vm.syncActiveLocaleToCore(core, savedTag = "fr")
        assertEquals("fr", core.getActiveLocale())
        assertEquals(listOf("fr"), core.setActiveLocaleCalls)

        Locale.setDefault(Locale.GERMANY)
        vm.syncActiveLocaleToCore(core, savedTag = null)
        assertEquals("de", core.getActiveLocale())
        assertEquals(listOf("fr", "de"), core.setActiveLocaleCalls)
    }

    @Test
    fun setLocalePreferenceUpdatesActiveLocaleBeforeAutoNotifyAndPushesToCore() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val (vm, core) = newViewModel()
        advanceUntilIdle()

        val versionBefore = SoulbeetMediaRepository.shared.localeVersion.value
        var versionDuringSetActiveLocale = -1L
        core.onSetActiveLocale = {
            versionDuringSetActiveLocale = SoulbeetMediaRepository.shared.localeVersion.value
        }

        vm.setLocalePreference("fr")
        vm.localePreferenceJob?.join()
        advanceUntilIdle()

        assertEquals("fr", vm.uiState.value.config.localePreference)
        assertEquals("fr", LocalizedContext.readSavedLocaleTag(app))
        assertEquals("fr", core.getActiveLocale())
        assertEquals(listOf("fr"), core.setActiveLocaleCalls)
        assertEquals(listOf<String?>("fr"), core.setLocalePreferenceCalls)
        assertEquals(
            "core.setActiveLocale must run before SoulbeetMediaRepository.notifyLocaleChanged",
            versionBefore,
            versionDuringSetActiveLocale,
        )
        assertTrue(SoulbeetMediaRepository.shared.localeVersion.value > versionBefore)

        // Switching back to Auto/System clears preference and propagates resolved OS locale.
        Locale.setDefault(Locale.GERMAN)
        val versionBeforeAuto = SoulbeetMediaRepository.shared.localeVersion.value
        vm.setLocalePreference(null)
        vm.localePreferenceJob?.join()
        advanceUntilIdle()

        assertNull(vm.uiState.value.config.localePreference)
        assertNull(LocalizedContext.readSavedLocaleTag(app))
        assertEquals("de", core.getActiveLocale())
        assertEquals(listOf("fr", "de"), core.setActiveLocaleCalls)
        assertEquals(listOf<String?>("fr", null), core.setLocalePreferenceCalls)
        assertTrue(SoulbeetMediaRepository.shared.localeVersion.value > versionBeforeAuto)
    }

    @Test
    fun openMatchesAreInTheNewLanguage() = runTest(testDispatcher) {
        val (vm, core) = newViewModel()
        SoulbeetCoreProvider.install(
            object : CoreClient by core {
                override suspend fun fetchImportChoices(item: String) =
                    matches(edition("r1", difference = "in ${core.getActiveLocale()}"))
            },
        )
        suspend fun difference(words: String) = vm.uiState.first { state ->
            state.matchPickers["a.flac"]?.draft?.found?.candidates?.single()?.difference == words
        }
        core.setActiveLocale("en")
        vm.findTransferMatches("a.flac")
        difference("in en")

        vm.setLocalePreference("fr")
        vm.localePreferenceJob?.join()
        assertTrue(difference("in fr").matchPickers.getValue("a.flac").isOpen)
    }

    @Test
    fun foregroundRefreshDuringLanguageChangeCannotUndoTheTap() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val (vm, core) = newViewModel()
        for (choice in listOf("fr", null)) {
            val saving = CompletableDeferred<Unit>()
            val finish = CompletableDeferred<Unit>()
            core.bootstrapResponse = bootstrap(core.getLocalePreference())
            core.setLocalePreferenceHandler = { tag ->
                saving.complete(Unit)
                finish.await()
                core.localePreferenceValue = tag
            }
            vm.setLocalePreference(choice)
            saving.await()
            try {
                vm.refreshBootstrapFromCore(core)
            } finally {
                finish.complete(Unit)
            }
            vm.localePreferenceJob?.join()
            advanceUntilIdle()
            assertEquals(choice, vm.uiState.value.config.localePreference)
            assertEquals(choice, AppPreferencesStore(app).getSnapshot().localePreference)
            assertEquals(choice, LocalizedContext.readSavedLocaleTag(app))
            assertEquals(choice, core.getLocalePreference())
        }
        assertEquals(listOf("fr", null), core.setLocalePreferenceCalls)
    }

    @Test
    fun lateBootstrapCannotApplyThePreviousAccountsLanguage() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val (vm, previous) = newViewModel()
        val requested = CompletableDeferred<Unit>()
        val reply = CompletableDeferred<FfiClientBootstrap>()
        previous.fetchBootstrapHandler = {
            requested.complete(Unit)
            reply.await()
        }
        val refresh = async { vm.refreshBootstrapFromCore(previous) }
        requested.await()
        val current = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { current }
        reply.complete(bootstrap("es"))
        assertNull(refresh.await())
        assertNull(vm.uiState.value.config.localePreference)
        assertNull(AppPreferencesStore(app).getSnapshot().localePreference)
        assertNull(LocalizedContext.readSavedLocaleTag(app))
        assertTrue(current.setActiveLocaleCalls.isEmpty())
    }

    @Test
    fun refreshBootstrapFromCoreAdoptsCleanServerLocaleWithoutEchoingPreference() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val (vm, core) = newViewModel()
        advanceUntilIdle()

        core.bootstrapResponse = bootstrap(locale = "es")
        val versionBefore = SoulbeetMediaRepository.shared.localeVersion.value

        vm.refreshBootstrapFromCore(core)
        advanceUntilIdle()

        assertEquals("es", vm.uiState.value.config.localePreference)
        assertEquals("es", LocalizedContext.readSavedLocaleTag(app))
        assertEquals("es", AppPreferencesStore(app).getSnapshot().localePreference)
        assertEquals("es", core.getActiveLocale())
        assertTrue(
            "Bootstrap adoption must NOT echo core.setLocalePreference back to server",
            core.setLocalePreferenceCalls.isEmpty(),
        )
        assertTrue(SoulbeetMediaRepository.shared.localeVersion.value > versionBefore)
    }

    @Test
    fun refreshBootstrapFromCoreAdoptsServerAutoResetAndUpdatesActiveLocaleToOsDefault() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val (vm, core) = newViewModel()
        advanceUntilIdle()

        vm.setLocalePreference("fr")
        vm.localePreferenceJob?.join()
        advanceUntilIdle()
        core.setLocalePreferenceCalls.clear()
        core.setActiveLocaleCalls.clear()

        Locale.setDefault(Locale.GERMANY)
        core.localeDirty = false
        core.bootstrapResponse = bootstrap(locale = null)

        vm.refreshBootstrapFromCore(core)
        advanceUntilIdle()

        assertNull(vm.uiState.value.config.localePreference)
        assertNull(LocalizedContext.readSavedLocaleTag(app))
        assertEquals("de", core.getActiveLocale())
        assertEquals(listOf("de"), core.setActiveLocaleCalls)
        assertTrue(core.setLocalePreferenceCalls.isEmpty())
    }

    @Test
    fun refreshBootstrapFromCorePreservesDirtyLocalLocaleWhenServerReturnsStaleValue() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val (vm, core) = newViewModel()
        advanceUntilIdle()

        // User selected French offline; local core still holds dirty "fr".
        vm.setLocalePreference("fr")
        vm.localePreferenceJob?.join()
        advanceUntilIdle()
        core.setLocalePreferenceCalls.clear()
        core.localeDirty = true

        // Server returns stale "de" because dirty flush failed transiently.
        core.bootstrapResponse = bootstrap(locale = "de")
        val versionBefore = SoulbeetMediaRepository.shared.localeVersion.value

        vm.refreshBootstrapFromCore(core)
        advanceUntilIdle()

        assertEquals("fr", vm.uiState.value.config.localePreference)
        assertEquals("fr", LocalizedContext.readSavedLocaleTag(app))
        assertEquals("fr", core.getLocalePreference())
        assertEquals("fr", core.getActiveLocale())
        assertEquals(versionBefore, SoulbeetMediaRepository.shared.localeVersion.value)
        assertTrue(core.setLocalePreferenceCalls.isEmpty())
    }

    @Test
    fun disconnectSessionClearsLocalePreferenceInUiStateDataStoreAndUiSync() = runTest(testDispatcher) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val (vm, _) = newViewModel()
        advanceUntilIdle()

        vm.setLocalePreference("ru")
        vm.localePreferenceJob?.join()
        advanceUntilIdle()

        assertEquals("ru", vm.uiState.value.config.localePreference)
        assertEquals("ru", AppPreferencesStore(app).getSnapshot().localePreference)
        assertEquals("ru", LocalizedContext.readSavedLocaleTag(app))

        vm.disconnectSession()
        vm.disconnectSessionJob?.join()
        advanceUntilIdle()

        assertNull(vm.uiState.value.config.localePreference)
        assertNull(AppPreferencesStore(app).getSnapshot().localePreference)
        assertNull(LocalizedContext.readSavedLocaleTag(app))
        assertTrue(AppCompatDelegate.getApplicationLocales().isEmpty)
    }
}
