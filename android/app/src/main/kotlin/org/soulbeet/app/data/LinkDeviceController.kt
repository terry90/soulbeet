package org.soulbeet.app.data

import android.os.SystemClock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch

/** The address the other device signs in at, also while there is no code that names it. */
data class LinkDeviceState(
    val username: String,
    val address: String,
    val isOpenHttp: Boolean,
    val view: LinkDeviceView,
)

/**
 * The open Link a Device sheet and its code. [scope] outlives the sheet and its screen, so that a
 * code which arrives after closing is revoked too. It must run on the main thread.
 */
class LinkDeviceController(
    private val scope: CoroutineScope,
    private val clock: () -> ClockReading = {
        ClockReading(System.currentTimeMillis(), SystemClock.elapsedRealtime())
    },
) {
    private val _state = MutableStateFlow<LinkDeviceState?>(null)

    /** Null while the sheet is closed. */
    val state: StateFlow<LinkDeviceState?> = _state.asStateFlow()

    private var server: PairingServer? = null
    private var session: LinkDeviceSession? = null

    /** Counts the codes asked for. What belongs to an earlier one is ignored. */
    private var run = 0

    /** The last press on the button that makes a code. */
    private var pressed: ClockReading? = null

    fun open(server: PairingServer, username: String, address: String, isOpenHttp: Boolean) {
        // The second of two quick taps on the row.
        if (this.server != null) return
        this.server = server
        _state.value = LinkDeviceState(username, address, isOpenHttp, LinkDeviceSession.creating(clock()).view())
        start(server)
    }

    fun close() {
        stop()
        server = null
        _state.value = null
    }

    /** A new code in the place of the one there is. The second tap of a double tap makes none. */
    fun again() {
        val now = clock()
        val isDouble = pressed?.let { now.since(it) < DOUBLE_PRESS_MS } == true
        pressed = now
        if (!isDouble) server?.let(::start)
    }

    fun checkAgain() {
        val now = clock()
        if (session?.checkAgain(now) == true) ask(now)
        refresh()
    }

    private val pending = mutableListOf<Job>()

    private fun request(block: suspend () -> Unit) {
        pending.removeAll { it.isCompleted }
        pending += scope.launch { block() }
    }

    /** Once closed, wait for both known codes and any creation that finishes late. */
    internal suspend fun awaitClosed() {
        pending.toList().joinAll()
    }

    /** Leaves the code there is, if any. */
    private fun stop() {
        run += 1
        val left = server
        val id = session?.open
        session = null
        if (left != null && id != null) request { left.revoke(id) }
    }

    private fun start(server: PairingServer) {
        stop()
        val mine = run
        show(LinkDeviceSession.creating(clock()))
        request {
            val sent = clock()
            val answer = server.create()
            if (run != mine) {
                if (answer is PairingAnswer.Told) server.revoke(answer.value.id)
                return@request
            }
            var now = clock()
            val next = when (answer) {
                is PairingAnswer.Told -> {
                    name(answer.value)
                    LinkDeviceSession.created(answer.value, sent, now)
                }
                is PairingAnswer.Refused -> LinkDeviceSession.failed(
                    // The session is fine, only this request was not understood.
                    answer.failure.takeIf { it != PairingFailure.Gone } ?: PairingFailure.Other,
                    now,
                )
            }
            // Before anything is shown, because the code may have ended on its way.
            var mustAsk = next.tick(now)
            show(next)
            while (true) {
                if (mustAsk) ask(now)
                if (!next.runs) return@request
                delay(TICK_MS)
                if (run != mine) return@request
                now = clock()
                mustAsk = next.tick(now)
                refresh()
            }
        }
    }

    private fun ask(sent: ClockReading) {
        val asked = server ?: return
        val id = session?.open ?: return
        val mine = run
        scope.launch {
            val answer = asked.status(id)
            if (run != mine) return@launch
            if (session?.answered(sent, clock(), answer) == true) request { asked.revoke(id) }
            if (run == mine) refresh()
        }
    }

    private fun show(next: LinkDeviceSession) {
        session = next
        refresh()
    }

    private fun name(code: PairingCode) {
        val shown = _state.value ?: return
        _state.value = shown.copy(address = code.serverUrl, isOpenHttp = shown.isOpenHttp || code.isOpenHttp)
    }

    private fun refresh() {
        val shown = _state.value ?: return
        _state.value = shown.copy(view = session?.view() ?: return)
    }

    private companion object {
        const val TICK_MS = 250L
        const val DOUBLE_PRESS_MS = 500L
    }
}
