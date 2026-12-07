package org.soulbeet.media

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor.AudioFormat
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.util.UnstableApi
import java.nio.ByteBuffer
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Media3 PCM [BaseAudioProcessor] applying ReplayGain linear scaling with click-free ~15ms
 * per-frame gain ramping and clean clipping clamps for 16-bit signed integer and 32-bit float PCM.
 *
 * Unsupported encodings are passed through by returning [AudioFormat.NOT_SET] from [onConfigure].
 */
@OptIn(UnstableApi::class)
class ReplayGainAudioProcessor : BaseAudioProcessor() {

    @Volatile
    private var targetGain: Float = 1.0f

    private var currentGain: Float = 1.0f
    private var activeRampTarget: Float = 1.0f
    private var rampFramesRemaining: Int = 0
    private var rampStepPerFrame: Float = 0.0f

    /**
     * Thread-safe target linear gain update callable from ExoPlayer/Main/UI threads.
     * Sanitizes non-finite inputs to unity gain (`1.0f`) and clamps into `0.05..4.0`.
     */
    fun setTargetGain(linearGain: Float) {
        targetGain = if (linearGain.isFinite()) {
            linearGain.coerceIn(
                ReplayGainCalculator.MIN_LINEAR_GAIN,
                ReplayGainCalculator.MAX_LINEAR_GAIN,
            )
        } else {
            1.0f
        }
    }

    /** Current sanitized target gain (exposed for observability and unit tests). */
    fun getTargetGain(): Float = targetGain

    override fun onConfigure(inputAudioFormat: AudioFormat): AudioFormat {
        val encoding = inputAudioFormat.encoding
        if (encoding != C.ENCODING_PCM_16BIT && encoding != C.ENCODING_PCM_FLOAT) {
            return AudioFormat.NOT_SET
        }
        return inputAudioFormat
    }

    override fun onFlush() {
        val target = targetGain
        currentGain = target
        activeRampTarget = target
        rampFramesRemaining = 0
        rampStepPerFrame = 0.0f
    }

    override fun onReset() {
        val target = targetGain
        currentGain = target
        activeRampTarget = target
        rampFramesRemaining = 0
        rampStepPerFrame = 0.0f
    }

    override fun queueInput(inputBuffer: ByteBuffer) {
        val remaining = inputBuffer.remaining()
        if (remaining <= 0) {
            return
        }

        val format = inputAudioFormat
        val encoding = format.encoding
        val bytesPerSample = when (encoding) {
            C.ENCODING_PCM_16BIT -> 2
            C.ENCODING_PCM_FLOAT -> 4
            else -> {
                val out = replaceOutputBuffer(remaining)
                out.put(inputBuffer)
                out.flip()
                return
            }
        }

        val channels = format.channelCount.coerceAtLeast(1)
        val frameBytes = channels * bytesPerSample
        val frameCount = remaining / frameBytes
        if (frameCount <= 0) {
            return
        }
        val processBytes = frameCount * frameBytes

        val desiredTarget = targetGain
        if (abs(desiredTarget - activeRampTarget) > GAIN_EPSILON) {
            val sampleRate = format.sampleRate.coerceAtLeast(8_000)
            val rampFrames = ((sampleRate.toFloat() * RAMP_DURATION_MS) / 1_000.0f)
                .roundToInt()
                .coerceAtLeast(1)
            activeRampTarget = desiredTarget
            rampFramesRemaining = rampFrames
            rampStepPerFrame = (desiredTarget - currentGain) / rampFrames.toFloat()
        }

        val output = replaceOutputBuffer(processBytes)

        // Zero-overhead pass-through when already settled at unity gain.
        if (rampFramesRemaining == 0 &&
            abs(currentGain - 1.0f) < GAIN_EPSILON &&
            abs(activeRampTarget - 1.0f) < GAIN_EPSILON
        ) {
            val originalLimit = inputBuffer.limit()
            inputBuffer.limit(inputBuffer.position() + processBytes)
            output.put(inputBuffer)
            inputBuffer.limit(originalLimit)
            output.flip()
            return
        }

        when (encoding) {
            C.ENCODING_PCM_16BIT -> processPcm16(inputBuffer, output, frameCount, channels)
            C.ENCODING_PCM_FLOAT -> processPcmFloat(inputBuffer, output, frameCount, channels)
        }

        output.flip()
    }

    private fun processPcm16(
        input: ByteBuffer,
        output: ByteBuffer,
        frameCount: Int,
        channels: Int,
    ) {
        for (frame in 0 until frameCount) {
            val gain = nextFrameGain()
            for (ch in 0 until channels) {
                val sample = input.short.toFloat()
                val scaled = (sample * gain)
                    .roundToInt()
                    .coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt())
                    .toShort()
                output.putShort(scaled)
            }
        }
    }

    private fun processPcmFloat(
        input: ByteBuffer,
        output: ByteBuffer,
        frameCount: Int,
        channels: Int,
    ) {
        for (frame in 0 until frameCount) {
            val gain = nextFrameGain()
            for (ch in 0 until channels) {
                val sample = input.float
                val scaled = (sample * gain).coerceIn(-1.0f, 1.0f)
                output.putFloat(scaled)
            }
        }
    }

    private fun nextFrameGain(): Float {
        if (rampFramesRemaining > 0) {
            rampFramesRemaining--
            currentGain = if (rampFramesRemaining == 0) {
                activeRampTarget
            } else {
                currentGain + rampStepPerFrame
            }
        }
        return currentGain
    }

    companion object {
        private const val RAMP_DURATION_MS: Float = 15.0f
        private const val GAIN_EPSILON: Float = 1e-5f
    }
}
