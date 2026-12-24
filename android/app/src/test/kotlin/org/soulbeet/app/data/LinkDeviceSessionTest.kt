package org.soulbeet.app.data

import java.io.File
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The clients in Rust run against the same cases. */
private const val CASES = "../../lib/shared/tests/link_device_session.json"

private fun reading(ms: Long, wall: Long = 0) = ClockReading(1_800_000_000_000 + ms + wall, 500 + ms)

private fun code() = PairingCode("pair-1", "https://music.example.com", "", "0000-0000", 90, false)

private fun JSONArray.objects(): List<JSONObject> = List(length(), ::getJSONObject)

/** One case and the clocks it runs by. The one on the wall can be [wall] off. */
private class LinkDeviceCase(case: JSONObject) {
    private val name: String = case.getString("name")
    private var ms = case.optLong("arrives_at", 100)
    private var wall = 0L
    private val session = if (case.has("refused_for")) {
        LinkDeviceSession.failed(PairingFailure.TooMany(case.getLong("refused_for")), reading(0))
    } else {
        LinkDeviceSession.created(code(), sent = reading(0), now = reading(ms))
    }
    private val questions = mutableListOf<ClockReading>()

    private fun now() = reading(ms, wall)

    /** Says whether the server had to be asked, as the cases write it. */
    private fun asks(mustAsk: Boolean): String {
        if (mustAsk) questions += now()
        return if (mustAsk) "asks" else ""
    }

    private fun tick(): String = asks(session.tick(now()))

    private fun answer(step: JSONObject): String {
        fun told(state: PairingState) = PairingAnswer.Told(
            PairingStatus(
                state,
                "Pixel 8".takeIf { state == PairingState.REDEEMED },
                if (step.has("expires_in")) step.getLong("expires_in") else null,
            ),
        )
        val answer = when (val word = step.optString("answer").ifEmpty { step.getString("answers") }) {
            "pending" -> told(PairingState.PENDING)
            "redeemed" -> told(PairingState.REDEEMED)
            "expired" -> told(PairingState.EXPIRED)
            "revoked" -> told(PairingState.REVOKED)
            "gone" -> PairingAnswer.Refused(PairingFailure.Gone)
            "signed_out" -> PairingAnswer.Refused(PairingFailure.SignedOut)
            "unreachable" -> PairingAnswer.Refused(PairingFailure.Unreachable)
            else -> error(word)
        }
        val sent = questions[step.optInt("to", questions.size) - 1]
        return if (session.answered(sent, now(), answer)) "revoke" else ""
    }

    fun run(step: JSONObject) {
        val place = "$name: $step"
        ms = step.optLong("at", ms)
        wall = step.optLong("wall", wall)
        if (step.has("pass_to")) {
            val end = step.getLong("pass_to")
            while (ms / 250 < end / 250) {
                ms = (ms / 250 + 1) * 250
                if (tick() == "asks" && step.has("answers")) answer(step)
            }
        }
        if (step.has("tick")) assertEquals(place, step.getString("tick"), tick())
        if (step.has("check_again")) {
            assertEquals(place, step.getString("check_again"), asks(session.checkAgain(now())))
        }
        if (step.has("answer")) assertEquals(place, step.optString("then"), answer(step))
        val see = step.optJSONObject("see") ?: return
        for (what in see.keys()) assertEquals("$place, $what", see.get(what).toString(), sees(what).toString())
    }

    private fun sees(what: String): Any {
        val view = session.view()
        val phase = when (val phase = view.phase) {
            LinkPhase.Creating -> "creating"
            LinkPhase.Live -> "live"
            LinkPhase.Checking -> "checking"
            is LinkPhase.Linked -> "linked"
            LinkPhase.Expired -> "expired"
            LinkPhase.Cancelled -> "cancelled"
            is LinkPhase.Failed -> when (phase.failure) {
                is PairingFailure.TooMany -> "too_many"
                PairingFailure.SignedOut -> "signed_out"
                else -> "failed"
            }
        }
        assertEquals(name, phase == "live", view.code != null)
        return when (what) {
            "phase" -> phase
            "device" -> (view.phase as? LinkPhase.Linked)?.device ?: JSONObject.NULL
            "left" -> view.leftSecs
            "unchecked" -> view.unchecked
            "asking" -> view.asking
            "runs" -> session.runs
            "said" -> when (view.news) {
                LinkNews.CREATING -> "creating"
                LinkNews.READY -> "ready"
                LinkNews.LAST_SECONDS -> "soon"
                LinkNews.UNCHECKED -> "unchecked"
                LinkNews.OVER -> "over"
                LinkNews.NOTHING -> "nothing"
            }
            else -> error(what)
        }
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class LinkDeviceSessionTest {
    @Test
    fun aCodeLivesAndEndsAsEveryClientAgrees() {
        val cases = JSONArray(File(CASES).readText()).objects()
        assertTrue(cases.isNotEmpty())
        for (case in cases) {
            val run = LinkDeviceCase(case)
            case.getJSONArray("steps").objects().forEach(run::run)
        }
    }

    @Test
    fun aCodeIsNotPrinted() {
        val session = LinkDeviceSession.created(code(), sent = reading(0), now = reading(100))
        val shown = session.view().toString()
        assertFalse(shown, "0000-0000" in shown)
    }
}
