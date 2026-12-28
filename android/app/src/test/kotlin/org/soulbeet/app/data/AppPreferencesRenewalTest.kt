package org.soulbeet.app.data

import android.app.Application
import androidx.datastore.preferences.core.MutablePreferences
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiNavidromeCredentials
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class AppPreferencesRenewalTest {
    @get:Rule val folder = TemporaryFolder()
    private val context = ApplicationProvider.getApplicationContext<Application>()
    private val file get() = File(folder.root, "app.preferences_pb")

    private suspend fun TestScope.openStore(
        legacy: (MutablePreferences.() -> Unit)? = null,
        check: suspend (AppPreferencesStore) -> Unit = {},
    ) {
        val job = Job()
        try {
            val data = PreferenceDataStoreFactory.create(scope = CoroutineScope(coroutineContext + job)) { file }
            if (legacy != null) data.edit { legacy.invoke(it) }
            else check(AppPreferencesStore(context, { it.reversed() }, { it.reversed() }, data))
        } finally {
            job.cancelAndJoin()
        }
    }

    private suspend fun AppPreferencesStore.login(): PersistedAppConfig {
        saveSession("https://music.example.com", StoredAuthKind.BEARER, "access", "mara")
        return getSnapshot()
    }

    @Test
    fun firstRegistrationAndRotatedSecretsSurviveRestartAndClearOnPasswordChangeAndLogout() = runTest {
        openStore(legacy = {
            this[stringPreferencesKey("server_url")] = "https://music.example.com"
            this[stringPreferencesKey("auth_kind")] = "bearer"
            this[stringPreferencesKey("auth_token")] = "access".reversed()
            this[stringPreferencesKey("username")] = "mara"
        })
        openStore { store ->
            val initial = store.getSnapshot()
            assertEquals("access", initial.authToken)
            assertNull(initial.renewalToken)
            val registered = initial.copy(renewalToken = "")
            assertFalse(initial.sameSession(registered))
            assertTrue(store.renewSession(initial, registered))
        }
        openStore { store ->
            val registered = store.getSnapshot()
            assertEquals("", registered.renewalToken)
            store.setDeviceName("Library")
            val renewed = registered.copy(authToken = "rotated", renewalToken = "durable")
            assertTrue(store.renewSession(registered, renewed))
            assertFalse(store.renewSession(registered, registered.copy(authToken = "late")))
            assertFalse(file.readText().contains("durable"))
        }
        openStore { store ->
            val renewed = store.getSnapshot()
            assertEquals("Library", renewed.deviceName)
            assertEquals("rotated", renewed.authToken)
            assertEquals("durable", renewed.renewalToken)
            assertNull(store.pendingEnrollment(renewed))
            val replaced = store.login()
            assertNull(replaced.renewalToken)
            assertTrue(store.renewSession(replaced, renewed))
            store.beginSignOut()
            assertNull(store.getSnapshot().renewalToken)
            assertEquals("durable", store.leavingAccount()?.renewalToken)
            assertFalse(store.renewSession(renewed, renewed.copy(authToken = "late")))
            store.clearSession()
        }
        openStore { store ->
            assertFalse(store.getSnapshot().isConfigured)
            assertNull(store.getSnapshot().renewalToken)
        }
    }

    @Test
    fun lostEnrollmentResponsesCanBeRetriedAfterRestartWithoutReusingTheSecretForAnotherLogin() = runTest {
        lateinit var enrollment: String
        openStore { store ->
            val initial = store.login()
            val attempts = List(2) { async { store.pendingEnrollment(initial) } }.awaitAll()
            enrollment = checkNotNull(attempts.first())
            assertTrue(enrollment.matches(Regex("[0-9a-f]{64}")))
            assertEquals(enrollment, attempts.last())
            assertFalse(file.readText().contains(enrollment))
        }
        openStore { store ->
            val initial = store.getSnapshot()
            assertNull(store.pendingEnrollment(initial.copy(authToken = "stale")))
            assertEquals(enrollment, store.pendingEnrollment(initial))
            val cookieOnly = initial.copy(authToken = "fresh", renewalToken = "")
            assertTrue(store.renewSession(initial, cookieOnly))
            val retry = checkNotNull(store.pendingEnrollment(cookieOnly))
            assertFalse(enrollment == retry)
            val anotherLogin = store.login()
            enrollment = checkNotNull(store.pendingEnrollment(anotherLogin))
            assertFalse(retry == enrollment)
            assertNull(store.getSnapshot().renewalToken)
            assertNull(store.leavingAccount())
            store.beginSignOut()
            assertNull(store.pendingEnrollment(anotherLogin))
            assertNull(store.getSnapshot().renewalToken)
            assertEquals(enrollment, store.leavingAccount()?.renewalToken)
        }
        openStore { store ->
            assertFalse(store.getSnapshot().isConfigured)
            assertEquals(enrollment, store.leavingAccount()?.renewalToken)
            store.clearSession()
            assertNull(store.leavingAccount())
            assertFalse(file.readText().contains(enrollment.reversed()))
        }
    }

    @Test
    fun onlyOneConcurrentSignInCanReplaceTheSessionAndItKeepsTheDeviceAndLibrary() = runTest {
        openStore { store ->
            val initial = store.login()
            val expected = initial.copy(renewalToken = "durable")
            assertTrue(store.renewSession(initial, expected))
            val library = FfiNavidromeCredentials(
                baseUrl = "https://library.example.com",
                username = "mara",
                subsonicSalt = "salt",
                subsonicToken = "token",
                apiVersion = "1.16.1",
                clientName = "Soulbeet",
            )
            store.saveNavidromeCredentials(library)
            val next = expected.copy(authKind = StoredAuthKind.COOKIE, authToken = "new", deviceId = "other", role = "admin")
            assertFalse(store.replaceSession(expected, next.copy(username = "other")))
            assertFalse(store.replaceSession(expected, next.copy(serverUrl = "https://other.example.com")))
            val attempts = listOf("first", "second").map { token ->
                async { store.replaceSession(expected, next.copy(authToken = token)) }
            }.awaitAll()
            assertEquals(1, attempts.count { it })
            val saved = store.getSnapshot()
            assertEquals(StoredAuthKind.COOKIE, saved.authKind)
            assertEquals(if (attempts.first()) "first" else "second", saved.authToken)
            assertNull(saved.renewalToken)
            assertEquals("admin", saved.role)
            assertEquals(initial.deviceId, saved.deviceId)
            assertEquals(library, saved.navidrome)
            store.beginSignOut()
            assertFalse(store.replaceSession(saved, next))
        }
    }

    @Test
    fun staleResponsesCannotOverwriteAnotherSessionOrAnOfflineChoice() = runTest {
        openStore { store ->
            val current = store.login()
            for (changed in listOf(
                current.copy(serverUrl = "https://another.example.com"),
                current.copy(username = "another"),
                current.copy(authKind = StoredAuthKind.COOKIE),
                current.copy(authToken = "another"),
                current.copy(renewalToken = "another"),
            )) {
                assertFalse(store.renewSession(changed, changed.copy(authToken = "late", renewalToken = "secret")))
            }
            store.setOfflineOnly(true)
            assertNull(store.pendingEnrollment(current))
            assertFalse(store.renewSession(current, current.copy(authToken = "late", renewalToken = "secret")))
            assertFalse(store.replaceSession(current, current.copy(authToken = "late")))
            assertEquals(current.copy(offlineOnly = true), store.getSnapshot())
        }
    }
}
