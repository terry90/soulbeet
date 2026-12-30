package org.soulbeet.app

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiMemberAccess
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiMemberPlayer
import org.soulbeet.corebindings.CoreClient

internal data class MemberRemoteState(
    val players: List<FfiMemberPlayer> = emptyList(),
    val access: FfiMemberAccess? = null,
    val busy: Boolean = false,
    val failure: Boolean = false,
    val grantFailed: Boolean = false,
    val unavailable: Boolean = false,
    val unsupported: Boolean = false,
)

internal data class MemberConnection(val core: CoreClient?, val account: String)

/** Only the open Devices sheet sees this music. It never becomes the phone's player. */
internal class MemberRemote(
    private val scope: CoroutineScope,
    private val dispatcher: () -> CoroutineDispatcher,
    private val connection: () -> MemberConnection?,
) {
    private val current = MutableStateFlow(MemberRemoteState())
    val state = current.asStateFlow()
    private var shown: MemberConnection? = null
    private var job: Job? = null

    fun sync() {
        val next = connection()
        if (next == shown) return
        close()
        shown = next ?: return
        refresh()
    }

    fun close() {
        shown = null
        job?.cancel()
        current.value = MemberRemoteState()
    }

    fun refresh() = watch {
        val access = request { memberAccess() }
        current.value = MemberRemoteState(access = access)
    }

    fun grant(revision: String, deviceId: String, username: String) {
        if (deviceId.isBlank() || username.isBlank()) return
        edit(revision, granting = true) { grantMember(revision, deviceId, username.trim()) }
    }

    fun revoke(revision: String, grantId: String) {
        val access = current.value.access ?: return
        if (access.grants.none { it.grantId == grantId }) return
        edit(revision, granting = false) { revokeMember(revision, grantId) }
    }

    private fun edit(revision: String, granting: Boolean, save: suspend CoreClient.() -> FfiMemberAccess) {
        if (current.value.access?.revision != revision) return
        watch {
            current.value = try {
                current.value.copy(access = request(save), busy = false)
            } catch (failure: Exception) {
                currentCoroutineContext().ensureActive()
                // Even if we lost the response, the server may have saved it. Only repeat the read.
                MemberRemoteState(access = request { memberAccess() }, failure = true, grantFailed = granting)
            }
        }
    }

    fun control(player: FfiMemberPlayer, action: FfiMemberAction) {
        val live = current.value.players.any { it.grantId == player.grantId && it.session == player.session }
        if (!live) return
        watch {
            request { controlMember(player.grantId, player.session, action) }
            // Let the receiver publish its actual state before we ask for it.
            delay(300)
        }
    }

    /** A press interrupts polling. Wait for the previous read to stop before starting a new one. */
    private fun watch(start: suspend MemberConnection.() -> Unit) {
        val session = shown ?: return
        if (session != connection()) return sync()
        if (session.core == null) {
            current.value = MemberRemoteState(unavailable = true)
            return
        }
        if (current.value.busy) return
        val previous = job
        previous?.cancel()
        current.value = current.value.copy(busy = true, unavailable = false, failure = false, grantFailed = false)
        job = scope.launch {
            previous?.join()
            try {
                session.start()
                while (true) {
                    val players = session.request { memberPlayers() }
                    current.value = current.value.copy(players = players, busy = false)
                    delay(2_000)
                }
            } catch (failure: Exception) {
                currentCoroutineContext().ensureActive()
                if (failure is CancellationException && failure !is TimeoutCancellationException) throw failure
                val oldServer = current.value.access == null && failure is FfiException.ServerHttp &&
                    failure.status.toInt() == 404
                current.value = MemberRemoteState(unavailable = !oldServer, unsupported = oldServer)
            }
        }
    }

    private suspend fun <T> MemberConnection.request(send: suspend CoreClient.() -> T): T {
        val answer = withTimeout(6_000) {
            withContext(dispatcher()) {
                check(this@request == connection())
                checkNotNull(core).send()
            }
        }
        currentCoroutineContext().ensureActive()
        check(this == connection())
        return answer
    }
}
