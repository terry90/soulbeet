package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.viewModelScope
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.job
import kotlinx.coroutines.test.TestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.rules.ExternalResource
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import java.util.UUID

/**
 * Main for tests with a [MainViewModel]. Its start reads settings on a real thread and comes back to
 * Main, also after a test that is over, so Main is given back only once everything has ended.
 * Somebody looks at the app meanwhile.
 */
@OptIn(ExperimentalCoroutinesApi::class)
class MainViewModelRule(private val dispatcher: TestDispatcher) : ExternalResource() {
    private val models = mutableListOf<MainViewModel>()

    /** Authenticated requests consult DataStore even when the screen already has an account. */
    suspend fun signIn(model: MainViewModel, config: PersistedAppConfig) {
        testPreferences().saveSession(config.serverUrl, config.authKind, config.authToken, config.username)
        model.uiState.first { it.config.sameSession(config) }
    }

    fun own(model: MainViewModel) = model.also { models += it }

    /**
     * Waits until the start is over and all that is stored has arrived. The settings come once more
     * after the start and would take the place of an account that a test puts in.
     */
    suspend fun started(model: MainViewModel) {
        model.uiState.first { !it.isBooting }
        settingsArrive(model)
    }

    override fun before() {
        Dispatchers.setMain(dispatcher)
        SoulbeetApplication.setForegroundForTesting(true)
    }

    override fun after() {
        try {
            runTest(dispatcher) {
                models.forEach {
                    it.disconnectSessionJob?.cancelAndJoin()
                    it.viewModelScope.end()
                }
                (ApplicationProvider.getApplicationContext<Application>() as? SoulbeetApplication)?.appScope?.end()
                // Not in an @After, which comes first: work of the test may still hold the settings then.
                testPreferences().clearTestSession()
            }
        } finally {
            SoulbeetApplication.setForegroundForTesting(false)
            Dispatchers.resetMain()
        }
    }

    private suspend fun CoroutineScope.end() = coroutineContext.job.cancelAndJoin()
}

/**
 * Waits until [model] has what is stored now. DataStore 1.1.1 never shows a write to a reader
 * that starts in the middle of it (b/431787506). One of two is seen, and after that every one.
 */
internal suspend fun settingsArrive(model: MainViewModel) {
    val store = AppPreferencesStore(ApplicationProvider.getApplicationContext())
    suspend fun rename() = store.setDeviceName("Phone ${UUID.randomUUID()}")
    val either = setOf(rename(), rename())
    model.uiState.first { it.config.deviceName in either }
    val last = rename()
    model.uiState.first { it.config.deviceName == last }
}

/** Robolectric has no Android Keystore. Store only synthetic credentials in its app preferences. */
internal fun testPreferences() = AppPreferencesStore(ApplicationProvider.getApplicationContext(), { it }, { it })

/** Sign-out keeps the server and the buttons of the lock screen. Robolectric shares both across tests. */
internal suspend fun AppPreferencesStore.clearTestSession() {
    saveSession(serverUrl = "", authKind = StoredAuthKind.NONE, authToken = "", username = "")
    clearSession()
    setLibrarySecondaryAction(PersistedAppConfig().librarySecondaryAction)
}
