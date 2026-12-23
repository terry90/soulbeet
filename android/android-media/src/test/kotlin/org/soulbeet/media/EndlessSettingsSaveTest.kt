package org.soulbeet.media

import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiEndlessState
import org.soulbeet.core.FfiEndlessSync

@RunWith(RobolectricTestRunner::class)
class EndlessSettingsSaveTest {
    private val repository = SoulbeetMediaRepository.shared
    private var fails = false
    private val core = object : FakeCoreClient() {
        override suspend fun syncEndlessSettings(
            previous: FfiEndlessSettings,
            edit: FfiEndlessSettings?,
            replay: Boolean,
            useLocal: Boolean?,
        ): FfiEndlessState {
            check(!fails)
            return FfiEndlessState(edit ?: previous, FfiEndlessSync.CURRENT)
        }
    }

    @After
    fun forget() = repository.clearEndlessSettings()

    @Test
    fun aChangeThatCannotBeKeptGivesBackWhatIsSaved() = runTest {
        repository.syncEndlessSettings(core, { true })
        val saved = repository.playbackState.value.endlessEnabled
        fails = true
        repository.syncEndlessSettings(core, { true }, edit = { it.copy(enabled = !saved) })
        repository.playbackState.value.let {
            assertEquals(saved, it.endlessEnabled)
            assertEquals(FfiEndlessSync.CURRENT, it.endlessSync)
            assertTrue(it.endlessNotSaved)
        }
        // A read on the side does not take the words back.
        fails = false
        repository.syncEndlessSettings(core, { true })
        assertTrue(repository.playbackState.value.endlessNotSaved)
        repository.syncEndlessSettings(core, { true }, edit = { it.copy(enabled = !saved) })
        assertFalse(repository.playbackState.value.endlessNotSaved)
        assertEquals(!saved, repository.playbackState.value.endlessEnabled)
    }
}
