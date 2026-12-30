package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiMemberAccess
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiMemberGrant
import org.soulbeet.core.FfiMemberPlayer
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class MemberRemoteTest {
    private val dispatcher = StandardTestDispatcher()

    @get:Rule val models = MainViewModelRule(dispatcher)

    private val stub = ConnectRemoteControlTest.StubCoreClient(emptyMap())
    private val tv = FfiMemberPlayer(
        "tv", "song", "Alex", "Living room", "Patterns", "Anna", true, 2500uL, 120000uL, .4f,
    )
    private var players = listOf(tv)
    private var playerReads = 0
    private var accessReads = 0
    private var access = FfiMemberAccess("initial", emptyList())
    private val commands = mutableListOf<Triple<String, String, FfiMemberAction>>()
    private var grants = 0
    private var revokes = 0
    private var delayPlayers: CompletableDeferred<Unit>? = null
    private var refuseRead: Exception? = null
    private var loseWrite = false
    private val server = object : CoreClient by stub {
        override suspend fun memberAccess(): FfiMemberAccess {
            accessReads++
            refuseRead?.let { throw it }
            return access
        }

        override suspend fun memberPlayers(): List<FfiMemberPlayer> {
            playerReads++
            val snapshot = players
            delayPlayers?.await()
            return snapshot
        }

        override suspend fun controlMember(grantId: String, session: String, action: FfiMemberAction) {
            commands += Triple(grantId, session, action)
            if (loseWrite) throw FfiException.Http("lost response")
        }

        override suspend fun grantMember(revision: String, deviceId: String, username: String): FfiMemberAccess {
            grants++
            assertEquals(access.revision, revision)
            access = FfiMemberAccess("added", listOf(FfiMemberGrant("mine", deviceId, "Phone", username)))
            if (loseWrite) throw FfiException.Http("lost response")
            return access
        }

        override suspend fun revokeMember(revision: String, grantId: String): FfiMemberAccess {
            revokes++
            assertEquals(access.revision, revision)
            assertEquals("mine", grantId)
            access = FfiMemberAccess("removed", emptyList())
            return access
        }
    }

    private fun TestScope.open(): MemberRemote {
        val panel = MemberRemote(backgroundScope, { dispatcher }) { MemberConnection(server, "Sam") }
        panel.sync()
        runCurrent()
        return panel
    }

    @Test
    fun onlyAVisibleOnlineSheetReadsAndItDoesNotTakeOverLocalPlayback() = runTest(dispatcher) {
        val model = models.own(MainViewModel(ApplicationProvider.getApplicationContext()))
        model.ioDispatcher = dispatcher
        models.started(model)
        model.coreClientProvider = { server }
        model.updateUiStateForTest { state ->
            state.copy(config = state.config.copy(
                serverUrl = "https://music.test", username = "Sam", authKind = StoredAuthKind.BEARER, authToken = "test",
            ))
        }
        runCurrent()
        assertEquals(0, accessReads)
        val remote = model.memberRemote
        model.setShowConnectSheet(true)
        runCurrent()
        assertEquals(players, remote.state.value.players)
        assertFalse(model.uiState.value.isRemoteControlling)
        advanceTimeBy(4_001)
        assertEquals(3, playerReads)
        assertEquals(1, accessReads)

        SoulbeetApplication.setForegroundForTesting(false)
        runCurrent()
        assertEquals(MemberRemoteState(), remote.state.value)
        advanceTimeBy(5_000)
        assertEquals(3, playerReads)
        SoulbeetApplication.setForegroundForTesting(true)
        runCurrent()
        assertEquals(players, remote.state.value.players)

        remote.control(tv, FfiMemberAction.Pause)
        model.updateUiStateForTest { it.copy(needsSignIn = true) }
        runCurrent()
        assertEquals(MemberRemoteState(), remote.state.value)
        assertTrue(commands.isEmpty())
        advanceTimeBy(5_000)
        assertEquals(4, playerReads)
        model.updateUiStateForTest { it.copy(needsSignIn = false) }
        runCurrent()
        assertEquals(players, remote.state.value.players)

        model.updateUiStateForTest { it.copy(config = it.config.copy(offlineOnly = true)) }
        runCurrent()
        assertEquals(MemberRemoteState(), remote.state.value)
        remote.control(tv, FfiMemberAction.Next)
        advanceTimeBy(5_000)
        assertEquals(5, playerReads)
        assertTrue(commands.isEmpty())
        assertTrue(stub.enqueuedMutations.isEmpty())
        assertTrue(stub.sentCommands.isEmpty())
        assertTrue(stub.moves.isEmpty())
        model.setShowConnectSheet(false)
    }

    @Test
    fun skipsAreSentOnceAndNeverForAReplacementSession() = runTest(dispatcher) {
        val remote = open()
        val next = FfiMemberAction.Next
        remote.control(tv, next)
        remote.control(tv, next)
        players = listOf(tv.copy(session = "again"))
        advanceTimeBy(2_001)
        assertEquals(listOf(Triple("tv", "song", next)), commands)
        remote.control(tv, FfiMemberAction.Seek(1uL))
        runCurrent()
        assertEquals(1, commands.size)
        players = emptyList()
        advanceTimeBy(2_001)
        assertTrue(remote.state.value.players.isEmpty())
        remote.control(tv.copy(session = "again"), next)
        runCurrent()
        assertEquals(1, commands.size)
    }

    @Test
    fun aSlowReadNeverOverlapsAndAClosedPanelNeverKeepsTheAnswer() = runTest(dispatcher) {
        val waiting = CompletableDeferred<Unit>()
        delayPlayers = waiting
        val remote = open()
        advanceTimeBy(4_001)
        assertEquals(1, playerReads)
        remote.close()
        waiting.complete(Unit)
        advanceTimeBy(6_001)
        assertEquals(MemberRemoteState(), remote.state.value)
        assertEquals(1, playerReads)
    }

    @Test
    fun missingCoreAndTimedOutRefreshClearThePanelUntilItCanReadAgain() = runTest(dispatcher) {
        var core: CoreClient? = null
        val remote = MemberRemote(backgroundScope, { dispatcher }) { MemberConnection(core, "Sam") }
        remote.sync()
        assertTrue(remote.state.value.unavailable)
        assertEquals(0, accessReads)

        core = server
        remote.sync()
        runCurrent()
        assertEquals(players, remote.state.value.players)
        delayPlayers = CompletableDeferred()
        advanceTimeBy(10_001)
        assertEquals(MemberRemoteState(unavailable = true), remote.state.value)
        remote.control(tv, FfiMemberAction.Pause)
        delayPlayers!!.complete(Unit)
        advanceTimeBy(4_001)
        assertEquals(2, playerReads)
        assertTrue(commands.isEmpty())
        remote.refresh()
        runCurrent()
        assertEquals(players, remote.state.value.players)
    }

    @Test
    fun changingAccountBeforeDispatchCancelsThePressAndDropsTheLastSong() = runTest(dispatcher) {
        var account: MemberConnection? = MemberConnection(server, "Sam")
        val remote = MemberRemote(backgroundScope, { dispatcher }) { account }
        remote.sync()
        runCurrent()
        assertEquals(players, remote.state.value.players)
        remote.control(tv, FfiMemberAction.Volume(.5f))
        account = null
        remote.sync()
        assertEquals(MemberRemoteState(), remote.state.value)
        players = emptyList()
        account = MemberConnection(server, "Dee")
        remote.sync()
        runCurrent()
        remote.control(tv, FfiMemberAction.Next)
        runCurrent()
        assertEquals(2, playerReads)
        assertTrue(remote.state.value.players.isEmpty())
        assertTrue(commands.isEmpty())
    }

    @Test
    fun oldServerAndLostControlAnswersStopPollingUntilAnExplicitRefresh() = runTest(dispatcher) {
        refuseRead = FfiException.ServerHttp(404u, "old server")
        val remote = open()
        assertTrue(remote.state.value.unsupported)
        assertEquals(0, playerReads)
        refuseRead = null
        remote.refresh()
        runCurrent()
        loseWrite = true
        remote.control(tv, FfiMemberAction.Pause)
        advanceTimeBy(6_001)
        assertEquals(1, commands.size)
        assertEquals(1, playerReads)
        assertTrue(remote.state.value.unavailable)
        assertTrue(remote.state.value.players.isEmpty())
        remote.refresh()
        runCurrent()
        assertEquals(1, commands.size)
        assertEquals(2, playerReads)
    }

    @Test
    fun ambiguousGrantIsReadBackAndNeverReplayedWithAFreshRevision() = runTest(dispatcher) {
        val remote = open()
        loseWrite = true
        remote.grant("initial", "phone", " Alex ")
        remote.grant("initial", "phone", "Alex")
        runCurrent()
        assertEquals(1, grants)
        assertEquals("Alex", remote.state.value.access!!.grants.single().username)
        assertTrue(remote.state.value.failure)
        assertTrue(remote.state.value.grantFailed)
        remote.grant("initial", "phone", "Alex")
        remote.revoke("initial", "mine")
        runCurrent()
        assertEquals(1, grants)
        assertEquals(0, revokes)
        remote.revoke("added", "mine")
        runCurrent()
        assertEquals(1, revokes)
        assertTrue(remote.state.value.access!!.grants.isEmpty())
        assertFalse(remote.state.value.failure)
    }
}
