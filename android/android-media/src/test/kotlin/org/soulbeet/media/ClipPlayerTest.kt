package org.soulbeet.media

import android.app.Application
import android.content.Intent
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Looper
import android.os.SystemClock
import androidx.media3.common.Player
import androidx.test.core.app.ApplicationProvider
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.time.Duration
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody
import okhttp3.ResponseBody.Companion.asResponseBody
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import okio.ForwardingSource
import okio.buffer
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.AudioDeviceInfoBuilder
import org.robolectric.shadows.ShadowAudioTrack
import org.robolectric.shadows.ShadowLog
import org.soulbeet.core.FfiClipReport
import org.soulbeet.core.FfiClipReport.ENDED
import org.soulbeet.core.FfiClipReport.FAILED
import org.soulbeet.core.FfiClipReport.INTERRUPTED
import org.soulbeet.core.FfiClipReport.READY
import org.soulbeet.core.FfiClipReport.SOUNDING

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class ClipPlayerTest {
    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val audio = shadowOf(app.getSystemService(AudioManager::class.java))
    private val asked = mutableListOf<Request>()
    private var code = 200
    private var body: () -> ResponseBody = { silence(seconds = 2).toResponseBody("audio/wav".toMediaType()) }
    private val clips = ClipPlayer(app) {
        OkHttpClient.Builder().addInterceptor { chain ->
            synchronized(asked) { asked += chain.request() }
            Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).code(code).message("X")
                .body(body()).build()
        }.build()
    }
    private val said = mutableListOf<FfiClipReport>()
    private var mayBeHeard = true

    private fun start(attempt: Int) = clips.start(attempt.toULong(), ADDRESS) {
        said += it
        mayBeHeard
    }

    private fun sound(attempt: Int) = clips.sound(attempt.toULong())
    private fun stop(attempt: Int, another: Boolean = false) = clips.stop(attempt.toULong(), another)

    private fun until(what: String, condition: () -> Boolean) {
        val end = System.nanoTime() + Duration.ofSeconds(20).toNanos()
        while (!condition()) {
            if (System.nanoTime() > end) throw AssertionError("$what, but $said")
            pass()
        }
    }

    private fun pass() {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(5))
        Thread.sleep(2)
    }

    private fun hear(report: FfiClipReport) = until("$report") { report in said }

    @After
    fun tearDown() {
        (1..3).forEach { stop(it) }
        ShadowAudioTrack.resetTest()
    }

    @Test
    fun itLoadsInSilenceAndTakesTheSoundOnlyWhenItIsTold() {
        start(1)
        hear(READY)
        assertFalse(clips.playing!!.playWhenReady)
        assertNull("nobody else falls silent yet", audio.lastAudioFocusRequest)
        assertEquals(listOf(READY), said)

        sound(1)
        assertEquals("not before the rules said so", 0f, clips.playing!!.volume)
        assertEquals(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT, audio.lastAudioFocusRequest.durationHint)
        hear(SOUNDING)
        assertEquals(1f, clips.playing!!.volume)
        hear(ENDED)
        assertEquals(1, asked.size)
    }

    @Test
    fun aClipThatPlaysTooLateIsNeverHeard() {
        mayBeHeard = false
        start(1)
        hear(READY)
        sound(1)
        hear(SOUNDING)
        assertEquals(0f, clips.playing!!.volume)
    }

    @Test
    fun aPhoneThatGivesNoSoundIsAFailedStart() {
        audio.setNextFocusRequestResponse(AudioManager.AUDIOFOCUS_REQUEST_FAILED)
        start(1)
        hear(READY)
        sound(1)
        assertEquals(listOf(READY, FAILED), said)
        assertFalse(clips.playing!!.playWhenReady)
    }

    @Test
    fun aRefusedAddressFailsOnceAndNoLogNamesIt() {
        code = 404
        start(1)
        hear(FAILED)
        repeat(50) { pass() }
        assertEquals(listOf(FAILED), said)
        assertEquals("nobody asks again", 1, asked.size)
        val logged = ShadowLog.getLogs().joinToString("\n") { "${it.msg} ${it.throwable?.stackTraceToString()}" }
        assertFalse(logged, "example.invalid" in logged)
    }

    /** A connection that gives a second of the clip and then nothing until [goesOn]. */
    private fun stallsAfterASecond(goesOn: () -> Boolean) {
        val clip = silence(seconds = 2)
        val sent = 44 + 16_000L
        body = {
            object : ForwardingSource(Buffer().write(clip)) {
                private var given = 0L
                @Volatile private var isClosed = false

                override fun read(sink: Buffer, byteCount: Long): Long {
                    while (given == sent && !goesOn()) {
                        if (isClosed) throw IOException("closed")
                        Thread.sleep(1)
                    }
                    val most = if (given < sent) sent - given else byteCount
                    return super.read(sink, minOf(byteCount, most)).also { given += it }
                }

                override fun close() {
                    isClosed = true
                    super.close()
                }
            }.buffer().asResponseBody("audio/wav".toMediaType(), clip.size.toLong())
        }
    }

    /** When the sound of a clip that sounds stops. */
    private fun silentSince(): Long {
        start(1)
        hear(READY)
        sound(1)
        hear(SOUNDING)
        until("a clip that waits") { clips.playing!!.playbackState == Player.STATE_BUFFERING }
        return SystemClock.elapsedRealtime()
    }

    @Test
    fun aClipThatStandsStillForASecondAndAHalfIsOver() {
        stallsAfterASecond { false }
        val since = silentSince()
        hear(FAILED)
        assertEquals(1_500.0, (SystemClock.elapsedRealtime() - since).toDouble(), 100.0)
        stop(1)
        repeat(400) { pass() }
        assertEquals(listOf(READY, SOUNDING, FAILED), said)
    }

    @Test
    fun aClipThatStandsStillForAMomentGoesOn() {
        var goesOn = false
        stallsAfterASecond { goesOn }
        val since = silentSince()
        until("a moment") { SystemClock.elapsedRealtime() - since >= 1_300 }
        goesOn = true
        hear(ENDED)
        assertFalse(FAILED in said)
    }

    @Test
    fun aCallOrAnotherAppInterruptsAndASignalDoesNot() {
        for (loss in listOf(AudioManager.AUDIOFOCUS_LOSS, AudioManager.AUDIOFOCUS_LOSS_TRANSIENT)) {
            said.clear()
            start(1)
            hear(READY)
            sound(1)
            val hears = audio.lastAudioFocusRequest.listener
            hears.onAudioFocusChange(AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK)
            assertFalse(INTERRUPTED in said)
            hears.onAudioFocusChange(loss)
            assertEquals(INTERRUPTED, said.last())
            stop(1)
        }
    }

    @Test
    fun pulledHeadphonesInterruptAlsoWhileItLoads() {
        start(1)
        app.sendBroadcast(Intent(AudioManager.ACTION_AUDIO_BECOMING_NOISY))
        hear(INTERRUPTED)
    }

    @Test
    fun anotherOutputInterruptsAndTheFirstOneDoesNot() {
        start(1)
        hear(READY)
        sound(1)
        hear(SOUNDING)
        ShadowAudioTrack.setRoutedDevice(output(AudioDeviceInfo.TYPE_BUILTIN_SPEAKER))
        repeat(5) { pass() }
        assertFalse(INTERRUPTED in said)
        ShadowAudioTrack.setRoutedDevice(output(AudioDeviceInfo.TYPE_BLUETOOTH_A2DP))
        hear(INTERRUPTED)
    }

    @Test
    fun afterAStopNothingIsLeft() {
        val before = app.dataDir.walk().toSet()
        val receivers = shadowOf(app).registeredReceivers.size
        start(1)
        hear(READY)
        sound(1)
        hear(SOUNDING)
        val player = clips.playing!!
        val focus = audio.lastAudioFocusRequest.audioFocusRequest
        stop(1)
        assertNull(clips.playing)
        assertEquals(Player.STATE_IDLE, player.playbackState)
        assertSame(focus, audio.lastAbandonedAudioFocusRequest)
        assertEquals(receivers, shadowOf(app).registeredReceivers.size)
        said.clear()
        app.sendBroadcast(Intent(AudioManager.ACTION_AUDIO_BECOMING_NOISY))
        repeat(20) { pass() }
        assertEquals(emptyList<FfiClipReport>(), said)
        assertEquals("nothing is saved", before, app.dataDir.walk().toSet())
    }

    @Test
    fun theNextClipKeepsTheSoundAndTheLastOneGivesItBack() {
        start(1)
        hear(READY)
        sound(1)
        val focus = audio.lastAudioFocusRequest
        stop(1, another = true)
        start(2)
        assertNull("other apps stay silent", audio.lastAbandonedAudioFocusRequest)
        val second = clips.playing
        stop(1)
        sound(1)
        assertSame("the first one is over", second, clips.playing)
        assertFalse(second!!.playWhenReady)
        said.clear()
        hear(READY)
        sound(2)
        assertSame(focus, audio.lastAudioFocusRequest)
        stop(2)
        assertNotNull(audio.lastAbandonedAudioFocusRequest)
    }

    private fun output(type: Int): AudioDeviceInfo = AudioDeviceInfoBuilder.newBuilder().setType(type).build()

    private companion object {
        const val ADDRESS = "https://example.invalid/clip.m4a"

        fun silence(seconds: Int): ByteArray {
            val rate = 8_000
            val size = seconds * rate * 2
            return ByteBuffer.allocate(44 + size).order(ByteOrder.LITTLE_ENDIAN)
                .put("RIFF".toByteArray()).putInt(36 + size).put("WAVEfmt ".toByteArray()).putInt(16)
                .putShort(1).putShort(1).putInt(rate).putInt(rate * 2).putShort(2).putShort(16)
                .put("data".toByteArray()).putInt(size).array()
        }
    }
}
