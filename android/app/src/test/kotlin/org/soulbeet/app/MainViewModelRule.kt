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

/**
 * Main for tests with a [MainViewModel]. Its start reads settings on a real thread and comes back to
 * Main, also after a test that is over, so Main is given back only once everything has ended.
 * Somebody looks at the app meanwhile.
 */
@OptIn(ExperimentalCoroutinesApi::class)
class MainViewModelRule(private val dispatcher: TestDispatcher) : ExternalResource() {
    private val models = mutableListOf<MainViewModel>()

    fun own(model: MainViewModel) = model.also { models += it }

    override fun before() {
        Dispatchers.setMain(dispatcher)
        SoulbeetApplication.setForegroundForTesting(true)
    }

    override fun after() {
        try {
            runTest(dispatcher) {
                models.forEach { it.viewModelScope.end() }
                (ApplicationProvider.getApplicationContext<Application>() as? SoulbeetApplication)?.appScope?.end()
            }
        } finally {
            SoulbeetApplication.setForegroundForTesting(false)
            Dispatchers.resetMain()
        }
    }

    private suspend fun CoroutineScope.end() = coroutineContext.job.cancelAndJoin()
}

/**
 * Waits for the start of a new model. What is stored comes in twice, and the later one would take the
 * place of what a test sets, so a changed setting follows it.
 */
internal suspend fun MainViewModel.hasStarted() {
    val stored = uiState.first { !it.isBooting }.config.oledMode
    AppPreferencesStore(ApplicationProvider.getApplicationContext()).setOledMode(!stored)
    uiState.first { it.config.oledMode != stored }
}
