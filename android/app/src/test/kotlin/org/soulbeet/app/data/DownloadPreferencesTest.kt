package org.soulbeet.app.data

import android.app.Application
import android.provider.Settings
import androidx.datastore.preferences.core.MutablePreferences
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.floatPreferencesKey
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.R
import org.soulbeet.media.OfflineSyncWorker
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class DownloadPreferencesTest {
    @get:Rule val folder = TemporaryFolder()
    private val context = ApplicationProvider.getApplicationContext<Application>()

    private suspend fun TestScope.openStore(
        legacy: (MutablePreferences.() -> Unit)? = null,
        check: suspend (AppPreferencesStore) -> Unit = {},
    ) {
        val job = Job()
        try {
            val data = PreferenceDataStoreFactory.create(
                migrations = if (legacy == null) listOf(AppPreferencesStore.autoDownloadMigration) else emptyList(),
                scope = CoroutineScope(coroutineContext + job),
                produceFile = { File(folder.root, "app.preferences_pb") },
            )
            if (legacy != null) {
                data.edit { legacy.invoke(it) }
            } else {
                check(AppPreferencesStore(context, { it }, { it }, data))
            }
        } finally {
            job.cancelAndJoin()
        }
    }

    @Test
    fun newInstallOnlyDownloadsDriveAndFavoritesOnUnmeteredNetworks() = runTest {
        repeat(3) {
            openStore { store ->
                val config = store.getSnapshot()
                assertFalse(config.followPlayingDevice)
                assertTrue(config.autoPinDriveMix)
                assertTrue(config.autoPinStarred)
                assertFalse(config.autoPinWeeklyRadar)
                assertFalse(config.autoPinActiveSeasonal)
                assertTrue(config.wifiOnlyAutoCache)
                assertEquals(OfflineSyncWorker.PROFILE_AUTO, config.qualityProfileKey)
            }
        }
    }

    @Test
    @Config(qualifiers = "television")
    fun tvStartsWithoutAutomaticDownloadsAndRemembersItsName() = runTest {
        openStore { store ->
            val config = store.getSnapshot()
            assertEquals(context.getString(R.string.android_tv_name), config.deviceName)
            assertFalse(config.autoPinDriveMix || config.autoPinStarred)
            assertFalse(config.autoPinWeeklyRadar || config.autoPinActiveSeasonal)
            store.setDeviceName("Den")
            store.setAutoPinStarred(true)
        }
        openStore { store ->
            val config = store.getSnapshot()
            assertEquals("Den", config.deviceName)
            assertTrue(config.autoPinStarred)
        }
    }

    @Test
    @Config(qualifiers = "television")
    fun aTvFollowsAndroidRenamesAfterLinking() = runTest {
        Settings.Global.putString(context.contentResolver, Settings.Global.DEVICE_NAME, "Google TV")
        openStore { store ->
            assertEquals("Google TV", store.getSnapshot().deviceName)
            store.saveSession("https://example.test", StoredAuthKind.BEARER, "token", "listener")
        }
        Settings.Global.putString(context.contentResolver, Settings.Global.DEVICE_NAME, "Kitchen")
        repeat(2) { openStore { assertEquals("Kitchen", it.getSnapshot().deviceName) } }
    }

    @Test
    @Config(qualifiers = "television")
    fun aTvRecognizesThePreviousDefaultAfterALanguageChange() = runTest {
        Settings.Global.putString(context.contentResolver, Settings.Global.DEVICE_NAME, "Kitchen")
        openStore(legacy = {
            this[stringPreferencesKey("device_id")] = "previous"
            this[stringPreferencesKey("device_name")] = "TV du salon"
        })
        repeat(2) { openStore { assertEquals("Kitchen", it.getSnapshot().deviceName) } }
    }

    @Test
    @Config(qualifiers = "television")
    fun aTvHasTheNameFromItsOwnSettings() = runTest {
        Settings.Global.putString(context.contentResolver, Settings.Global.DEVICE_NAME, " Kitchen ")
        openStore { store ->
            assertEquals("Kitchen", store.getSnapshot().deviceName)
            assertEquals("Kitchen", store.getSnapshot().deviceName)
        }
    }

    @Test
    @Config(qualifiers = "television")
    fun aTvLinkedBeforeTakesTheNameFromItsSettingsAndKeepsAChosenOne() = runTest {
        Settings.Global.putString(context.contentResolver, Settings.Global.DEVICE_NAME, "Kitchen")
        openStore(legacy = {
            this[stringPreferencesKey("device_id")] = "previous"
            this[stringPreferencesKey("device_name")] = context.getString(R.string.android_tv_name)
        })
        openStore { store ->
            assertEquals("Kitchen", store.getSnapshot().deviceName)
            assertEquals("previous", store.getSnapshot().deviceId)
            store.setDeviceName("Den")
            assertEquals("Den", store.getSnapshot().deviceName)
        }
    }

    @Test
    fun upgradeKeepsImplicitDownloadsAndSubsequentExplicitChoices() = runTest {
        openStore(legacy = { this[stringPreferencesKey("device_id")] = "previous" })
        repeat(3) {
            openStore { store ->
                val config = store.getSnapshot()
                assertEquals("previous", config.deviceId)
                assertTrue(config.autoPinWeeklyRadar)
                assertTrue(config.autoPinActiveSeasonal)
            }
        }
        openStore { it.setAutoPinWeeklyRadar(false) }
        openStore {
            val config = it.configFlow.first()
            assertFalse(config.autoPinWeeklyRadar)
            assertTrue(config.autoPinActiveSeasonal)
        }
    }

    @Test
    fun anUpgradeKeepsControlLocalUntilThisPhoneOptsIn() = runTest {
        openStore(legacy = { this[stringPreferencesKey("device_id")] = "previous" })
        repeat(2) { openStore { assertFalse(it.getSnapshot().followPlayingDevice) } }
        openStore { it.setFollowPlayingDevice(true) }
        repeat(2) {
            openStore {
                val config = it.getSnapshot()
                assertEquals("previous", config.deviceId)
                assertTrue(config.followPlayingDevice)
            }
        }
    }

    @Test
    fun previousOffModeStaysOffUntilEnabled() = runTest {
        openStore(legacy = { this[stringPreferencesKey("replay_gain_mode")] = "off" })
        repeat(3) {
            openStore { store ->
                val config = store.getSnapshot()
                assertEquals("off", config.replayGainMode)
                assertEquals("track", config.lastEnabledReplayGainMode)
            }
        }
    }

    @Test
    fun disablingVolumeLevelingRemembersThePreviousMethodAndAdjustment() = runTest {
        openStore(legacy = {
            this[stringPreferencesKey("replay_gain_mode")] = "album"
            this[floatPreferencesKey("replay_gain_preamp_db")] = -2.5f
        })
        for (method in listOf("album", "auto", "track")) {
            openStore { store ->
                if (method != "album") store.setReplayGainMode(method)
                assertEquals(method, store.getSnapshot().lastEnabledReplayGainMode)
                store.setReplayGainMode("off")
            }
            repeat(2) {
                openStore { store ->
                    val config = store.getSnapshot()
                    assertEquals("off", config.replayGainMode)
                    assertEquals(method, config.lastEnabledReplayGainMode)
                    assertEquals(-2.5f, config.replayGainPreampDb, 0f)
                    store.setReplayGainMode("off")
                }
            }
            openStore { store ->
                store.setReplayGainMode(store.getSnapshot().lastEnabledReplayGainMode)
                assertEquals(method, store.getSnapshot().replayGainMode)
            }
        }
    }

    @Test
    fun upgradePreservesCustomDownloadsAndOnlyFillsMissingSwitch() = runTest {
        openStore(legacy = {
            this[booleanPreferencesKey("auto_pin_active_seasonal")] = false
            this[booleanPreferencesKey("auto_pin_drive_mix")] = false
            this[booleanPreferencesKey("wifi_only_auto_cache")] = false
            this[longPreferencesKey("cache_max_audio_bytes")] = 123456789L
            this[stringPreferencesKey("quality_profile")] = OfflineSyncWorker.PROFILE_LOSSLESS_FLAC
        })
        repeat(3) {
            openStore { store ->
                val config = store.getSnapshot()
                assertFalse(config.autoPinDriveMix)
                assertFalse(config.autoPinActiveSeasonal)
                assertFalse(config.wifiOnlyAutoCache)
                assertTrue(config.autoPinWeeklyRadar)
                assertEquals(123456789L, config.cacheMaxAudioBytes)
                assertEquals(OfflineSyncWorker.PROFILE_LOSSLESS_FLAC, config.qualityProfileKey)
            }
        }
    }
}
