package org.soulbeet.app.data

import android.os.SystemClock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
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
    private var changed = clock()

    fun open(server: PairingServer, username: String, address: String, isOpenHttp: Boolean) {
        close()
        this.server = server
        val now = clock()
        _state.value = LinkDeviceState(username, address, isOpenHttp, LinkDeviceSession.creating(now).view(now))
        start(server)
    }

    fun close() {
        stop()
        server = null
        _state.value = null
    }

    /** A new code in the place of the one that ended. */
    fun again() {
        server?.takeIf { isMeant() }?.let(::start)
    }

    fun done() {
        if (isMeant()) close()
    }

    fun checkAgain() {
        val now = clock()
        if (session?.checkAgain(now) == true) ask(now)
        refresh(now)
    }

    /** Whether the buttons have been what they are for long enough to be meant. */
    private fun isMeant(): Boolean = clock().since(changed) >= STRAY_PRESS_MS

    /** Leaves the code there is, if any. */
    private fun stop() {
        run += 1
        val left = server
        val id = session?.open
        session = null
        if (left != null && id != null) scope.launch { left.revoke(id) }
    }

    private fun start(server: PairingServer) {
        stop()
        val mine = run
        show(LinkDeviceSession.creating(clock()))
        scope.launch {
            val sent = clock()
            val answer = server.create()
            if (run != mine) {
                if (answer is PairingAnswer.Told) server.revoke(answer.value.id)
                return@launch
            }
            val now = clock()
            show(
                when (answer) {
                    is PairingAnswer.Told -> {
                        name(answer.value)
                        LinkDeviceSession.created(answer.value, sent, now)
                    }
                    is PairingAnswer.Refused -> LinkDeviceSession.failed(
                        // The session is fine, only this request was not understood.
                        answer.failure.takeIf { it != PairingFailure.Gone } ?: PairingFailure.Other,
                        now,
                    )
                },
            )
            while (session?.runs(clock()) == true) {
                delay(TICK_MS)
                if (run != mine) return@launch
                val moment = clock()
                val mustAsk = session?.tick(moment) == true
                refresh(moment)
                if (mustAsk) ask(moment)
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
            val now = clock()
            if (session?.answered(sent, now, answer) == true) asked.revoke(id)
            if (run == mine) refresh(clock())
        }
    }

    private fun show(next: LinkDeviceSession) {
        session = next
        refresh(clock())
    }

    private fun name(code: PairingCode) {
        val shown = _state.value ?: return
        _state.value = shown.copy(address = code.serverUrl, isOpenHttp = shown.isOpenHttp || code.isOpenHttp)
    }

    private fun refresh(now: ClockReading) {
        val shown = _state.value ?: return
        val view = session?.view(now) ?: return
        if (shown.view.phase != view.phase) changed = now
        _state.value = shown.copy(view = view)
    }

    private companion object {
        const val TICK_MS = 250L

        /** A finger on its way to a button when the sheet changed under it. */
        const val STRAY_PRESS_MS = 600L
    }
}
