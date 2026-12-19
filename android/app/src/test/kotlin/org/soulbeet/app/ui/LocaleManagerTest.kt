package org.soulbeet.app.ui

import android.app.Application
import android.app.NotificationManager
import android.content.Context
import android.content.ContextWrapper
import android.content.SharedPreferences
import androidx.appcompat.app.AppCompatDelegate
import androidx.core.os.LocaleListCompat
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.R
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.SoulbeetMediaRepository
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class LocaleManagerTest {

    @After
    fun tearDown() {
        val context = ApplicationProvider.getApplicationContext<Application>()
        runBlocking {
            AppPreferencesStore(context).setLocalePreference(null)
        }
        LocalizedContext.writeSavedLocaleTag(context, null)
        AppCompatDelegate.setApplicationLocales(LocaleListCompat.getEmptyLocaleList())
    }

    @Test
    fun appPreferencesStoreMirrorsLocalePreferenceToUiSyncPrefs() = runTest {
        val context = ApplicationProvider.getApplicationContext<Application>()
        val store = AppPreferencesStore(context)

        store.setLocalePreference("fr")
        assertEquals("fr", store.localePreference.first())
        assertEquals("fr", LocalizedContext.readSavedLocaleTag(context))

        store.setLocalePreference(null)
        assertNull(store.localePreference.first())
        assertNull(LocalizedContext.readSavedLocaleTag(context))
    }

    @Test
    @Config(application = Application::class)
    fun startupSnapshotCannotOverwriteANewerLocale() = runTest {
        val context = ApplicationProvider.getApplicationContext<Application>()
        val store = AppPreferencesStore(context)
        store.setLocalePreference(null)
        val snapshotRead = CountDownLatch(1)
        val resumeSnapshot = CountDownLatch(1)
        val startupContext = object : ContextWrapper(context) {
            override fun getApplicationContext(): Context = this

            override fun getSharedPreferences(name: String?, mode: Int): SharedPreferences {
                // Pause after the DataStore read, at the first access to the shared UI preferences.
                if (name == LocalizedContext.UI_SYNC_PREFS_NAME) {
                    snapshotRead.countDown()
                    check(resumeSnapshot.await(5, TimeUnit.SECONDS))
                }
                return super.getSharedPreferences(name, mode)
            }
        }
        val startup = async(Dispatchers.IO) {
            withTimeout(10_000) { AppPreferencesStore(startupContext).getSnapshot() }
        }
        try {
            assertTrue(snapshotRead.await(5, TimeUnit.SECONDS))
            store.setLocalePreference("fr")
            assertEquals("fr", LocalizedContext.readSavedLocaleTag(context))
        } finally {
            resumeSnapshot.countDown()
        }
        assertNull(startup.await().localePreference)
        assertEquals("fr", store.localePreference.first())
        assertEquals("fr", LocalizedContext.readSavedLocaleTag(context))
    }

    @Test
    fun applyAppLocaleUpdatesChannelMediaRepoAndCoreCallback() = runTest {
        val context = ApplicationProvider.getApplicationContext<Application>()
        val versionBefore = SoulbeetMediaRepository.shared.localeVersion.value
        var notifiedLocale: String? = null
        var versionAtCoreCallback = -1L

        LocaleManager.applyAppLocale(
            context = context,
            tag = "de",
            onCoreLocaleUpdated = {
                notifiedLocale = it
                versionAtCoreCallback = SoulbeetMediaRepository.shared.localeVersion.value
            },
        )

        assertEquals("de", notifiedLocale)
        assertEquals(
            "Core active locale must update BEFORE SoulbeetMediaRepository notifies Android Auto",
            versionBefore,
            versionAtCoreCallback,
        )
        assertTrue(SoulbeetMediaRepository.shared.localeVersion.value > versionBefore)
        val nm = context.getSystemService(NotificationManager::class.java)
        assertNotNull(nm.getNotificationChannel(ShareNotificationManager.CHANNEL_ID))

        // Verify app-level strings resolve cleanly via LocalizedContext for all complete locales.
        assertEquals("Automatique (Système)", LocalizedContext.wrap(context, "fr").getString(R.string.settings_language_auto))
        assertEquals("Automatisch (System)", LocalizedContext.wrap(context, "de").getString(R.string.settings_language_auto))
        assertEquals("Automático (Sistema)", LocalizedContext.wrap(context, "es").getString(R.string.settings_language_auto))
        assertEquals("Авто (система)", LocalizedContext.wrap(context, "ru").getString(R.string.settings_language_auto))
        assertEquals("Auto (System)", LocalizedContext.wrap(context, "en").getString(R.string.settings_language_auto))
    }
}
