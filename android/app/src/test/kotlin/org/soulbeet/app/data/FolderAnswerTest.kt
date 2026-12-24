package org.soulbeet.app.data

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Test

class FolderAnswerTest {
    private val answers = ArrayDeque<CompletableDeferred<Boolean?>>()
    private val folder = FolderAnswer(CoroutineScope(Dispatchers.Unconfined)) {
        CompletableDeferred<Boolean?>().also(answers::addLast).await()
    }

    private fun answer(hasFolder: Boolean?) = answers.removeFirst().complete(hasFolder)

    @Test
    fun aFailedQuestionIsNoMissingFolder() {
        folder.ask()
        assertEquals(FolderCheck.CHECKING, folder.check.value)
        answer(null)
        assertEquals(FolderCheck.UNKNOWN, folder.check.value)
        folder.ask()
        assertEquals(FolderCheck.CHECKING, folder.check.value)
        answer(false)
        assertEquals(FolderCheck.MISSING, folder.check.value)
        // Back from Settings the link stays until the answer is there.
        folder.ask()
        assertEquals(FolderCheck.MISSING, folder.check.value)
        answer(true)
        assertEquals(FolderCheck.READY, folder.check.value)
        folder.ask()
        answer(null)
        assertEquals("what is known counts", FolderCheck.READY, folder.check.value)
    }

    @Test
    fun anOlderAnswerNeverReplacesANewerOne() {
        folder.ask()
        folder.ask()
        val old = answers.removeFirst()
        answer(true)
        old.complete(false)
        assertEquals(FolderCheck.READY, folder.check.value)
    }

    @Test
    fun theAnswerOfOneServerSaysNothingAboutAnother() {
        folder.ask()
        folder.forget()
        answer(true)
        assertEquals(FolderCheck.CHECKING, folder.check.value)
    }
}
