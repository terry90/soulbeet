package org.soulbeet.app.data

/** A code that signs another device in. Not a data class, so that no log prints it. */
class PairingCode(
    val id: String,
    val serverUrl: String,
    val qrUri: String,
    val manualCode: String,
    val lastsSecs: Long,
    val isOpenHttp: Boolean,
)

enum class PairingState { PENDING, REDEEMED, EXPIRED, REVOKED }

data class PairingStatus(
    val state: PairingState,
    val deviceName: String? = null,
    /** By the server's clock. */
    val expiresInSecs: Long? = null,
)

/** Why a request about a code failed, for the listener's own language. */
sealed interface PairingFailure {
    /** The next code is possible after these seconds. */
    data class TooMany(val seconds: Long) : PairingFailure

    /** The account still has the password it was given. */
    data object ChoosePassword : PairingFailure
    data object SignedOut : PairingFailure
    data object Unreachable : PairingFailure

    /** The server does not know this code. */
    data object Gone : PairingFailure
    data object Other : PairingFailure
}

sealed interface PairingAnswer<out T> {
    class Told<T>(val value: T) : PairingAnswer<T>
    class Refused(val failure: PairingFailure) : PairingAnswer<Nothing>
}

/** The clock on the wall and one that nobody can set, at the same moment. */
data class ClockReading(val wallMs: Long, val steadyMs: Long) {
    /** The longer of both, so a clock that was set back does not make a code last longer. */
    fun since(earlier: ClockReading): Long =
        maxOf(wallMs - earlier.wallMs, steadyMs - earlier.steadyMs, 0L)

    fun jumpedSince(earlier: ClockReading): Boolean {
        val apart = (wallMs - earlier.wallMs) - (steadyMs - earlier.steadyMs)
        return apart > CLOCK_JUMP_MS || apart < -CLOCK_JUMP_MS
    }

    private companion object {
        const val CLOCK_JUMP_MS = 2_000L
    }
}

sealed interface LinkPhase {
    data object Creating : LinkPhase
    data object Live : LinkPhase

    /**
     * The clocks disagree about the time that passed. The code is hidden until the server says that
     * it still works.
     */
    data object Checking : LinkPhase
    data class Linked(val device: String?) : LinkPhase
    data object Expired : LinkPhase
    data object Cancelled : LinkPhase
    data class Failed(val failure: PairingFailure) : LinkPhase
}

/** The last news, which a screen reader hears by itself. None of it comes twice. */
enum class LinkNews { CREATING, READY, LAST_SECONDS, UNCHECKED, OVER, NOTHING }

/** What the sheet shows now. */
data class LinkDeviceView(
    val phase: LinkPhase,
    /** Only there while it works. */
    val code: PairingCode? = null,
    /** Until the code ends, or until the next one may be made. */
    val leftSecs: Long = 0,
    val lastsSecs: Long = 0,
    /** The server did not say how the code is. */
    val unchecked: Boolean = false,
    /** The listener asked for that check. */
    val asking: Boolean = false,
    val news: LinkNews = LinkNews.NOTHING,
)

/** One code from its request to its end, by the rules of the dialog on the web. */
class LinkDeviceSession private constructor(
    private var phase: LinkPhase,
    private var news: LinkNews,
    /** When something happened last. Everything shown is from then. */
    private var now: ClockReading,
) {
    private var code: PairingCode? = null

    /** The id of a code whose end the server has not told yet. */
    var open: String? = null
        private set
    private var from = now
    private var lastsMs = 0L
    private var lastsSecs = 0L
    private var ticked = now
    private var asked: ClockReading? = null
    private var heard = now
    private var misses = 0
    private var byHand = false
    private var lastSecsSaid = false

    /** Whether time or the server can still change something. */
    val runs: Boolean get() = open != null || leftMs > 0

    private val leftMs: Long get() = (lastsMs - now.since(from)).coerceAtLeast(0)

    private val leftSecs: Long get() = (leftMs + 999) / 1_000

    private val unchecked: Boolean
        get() = when (phase) {
            LinkPhase.Live -> misses > QUIET_MISSES
            LinkPhase.Checking -> misses > 0
            else -> false
        }

    fun view(): LinkDeviceView {
        val counts = phase == LinkPhase.Live || phase is LinkPhase.Failed
        return LinkDeviceView(
            phase = phase,
            code = code.takeIf { phase == LinkPhase.Live },
            leftSecs = if (counts) leftSecs else 0,
            lastsSecs = lastsSecs,
            unchecked = unchecked,
            asking = unchecked && byHand,
            news = news,
        )
    }

    private fun missed() {
        val before = unchecked
        misses += 1
        byHand = false
        if (unchecked && !before) news = LinkNews.UNCHECKED
    }

    private fun heardAgain() {
        misses = 0
        byHand = false
        if (news == LinkNews.UNCHECKED) news = LinkNews.NOTHING
    }

    /** Lets time pass. Says whether the server must be asked about the code now. */
    fun tick(now: ClockReading): Boolean {
        val jumped = now.jumpedSince(ticked)
        ticked = now
        this.now = now
        if (jumped && (phase == LinkPhase.Live || phase == LinkPhase.Checking)) {
            phase = LinkPhase.Checking
            heardAgain()
            return ask(now)
        }
        if (asked?.let { now.since(it) >= ANSWER_WAIT_MS } == true) {
            asked = null
            heard = now
            missed()
        }
        when {
            phase == LinkPhase.Live && leftSecs == 0L -> {
                end(LinkPhase.Expired)
                return ask(now)
            }
            phase == LinkPhase.Live && leftSecs <= LAST_SECS && !lastSecsSaid -> {
                lastSecsSaid = true
                if (leftSecs >= LAST_SECS_SAID_UNTIL) news = LinkNews.LAST_SECONDS
            }
            phase == LinkPhase.Checking && leftSecs == 0L && misses > 0 -> end(LinkPhase.Expired)
        }
        return asked == null && now.since(heard) >= POLL_MS && ask(now)
    }

    /** The listener wants to know now. */
    fun checkAgain(now: ClockReading): Boolean {
        this.now = now
        byHand = true
        return ask(now)
    }

    private fun ask(now: ClockReading): Boolean {
        if (open == null) return false
        asked = now
        return true
    }

    private fun end(phase: LinkPhase) {
        if (this.phase != phase) news = LinkNews.OVER
        this.phase = phase
        code = null
        misses = 0
        byHand = false
    }

    private fun settle(phase: LinkPhase) {
        end(phase)
        open = null
        lastsMs = 0
    }

    /**
     * Takes the answer to a question sent at [sent]. Says whether the code must be revoked, because
     * it still works although nobody sees it any longer.
     */
    fun answered(sent: ClockReading, now: ClockReading, answer: PairingAnswer<PairingStatus>): Boolean {
        if (open == null) return false
        this.now = now
        val latest = asked == sent
        if (latest) {
            asked = null
            heard = now
        }
        val expired = phase == LinkPhase.Expired
        when (answer) {
            is PairingAnswer.Told -> when (answer.value.state) {
                PairingState.REDEEMED -> settle(LinkPhase.Linked(answer.value.deviceName))
                PairingState.EXPIRED -> settle(LinkPhase.Expired)
                PairingState.REVOKED -> if (expired) open = null else settle(LinkPhase.Cancelled)
                // One from before the last question knows nothing about a jump since then.
                PairingState.PENDING -> when {
                    expired -> return true
                    latest -> stillWorks(sent, answer.value.expiresInSecs)
                }
            }
            is PairingAnswer.Refused -> when (answer.failure) {
                PairingFailure.SignedOut -> settle(LinkPhase.Failed(PairingFailure.SignedOut))
                PairingFailure.Gone ->
                    settle(if (expired || leftMs == 0L) LinkPhase.Expired else LinkPhase.Cancelled)
                else -> if (latest) {
                    missed()
                    if (expired && misses > QUIET_MISSES) {
                        open = null
                        return true
                    }
                }
            }
        }
        return false
    }

    private fun stillWorks(sent: ClockReading, expiresInSecs: Long?) {
        heardAgain()
        if (expiresInSecs != null) {
            val left = lifetimeMs(expiresInSecs)
            val sooner = left - now.since(sent) < leftMs
            if (phase == LinkPhase.Checking || sooner) {
                from = sent
                lastsMs = left
            }
        }
        if (phase == LinkPhase.Checking && leftMs > 0) phase = LinkPhase.Live
    }

    companion object {
        const val LAST_SECS = 30L

        /** Later than this, 30 seconds would not be true any longer. */
        private const val LAST_SECS_SAID_UNTIL = 28L
        private const val POLL_MS = 2_000L
        private const val ANSWER_WAIT_MS = 5_000L

        /** One lost answer or two are not worth a word. */
        private const val QUIET_MISSES = 2

        /** The server counts whole seconds. */
        private const val ROUNDING_MS = 1_000L

        private fun lifetimeMs(secs: Long): Long = (secs * 1_000 - ROUNDING_MS).coerceAtLeast(0)

        fun creating(now: ClockReading) = LinkDeviceSession(LinkPhase.Creating, LinkNews.CREATING, now)

        fun failed(failure: PairingFailure, now: ClockReading) =
            LinkDeviceSession(LinkPhase.Failed(failure), LinkNews.OVER, now).apply {
                if (failure is PairingFailure.TooMany) lastsMs = failure.seconds * 1_000
            }

        /** Counts from when the code was asked for, because the way back takes time too. */
        fun created(code: PairingCode, sent: ClockReading, now: ClockReading) =
            LinkDeviceSession(LinkPhase.Live, LinkNews.READY, now).apply {
                this.code = code
                open = code.id
                from = sent
                lastsMs = lifetimeMs(code.lastsSecs)
                lastsSecs = code.lastsSecs
                ticked = sent
            }
    }
}
