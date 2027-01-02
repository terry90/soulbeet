package org.soulbeet.app.ui.components

import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RadialGradient
import android.graphics.Shader
import androidx.compose.animation.core.withInfiniteAnimationFrameNanos
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/** Only the highlights redraw. The image, text and play button stay still. */
@Composable
internal fun SleeveMotion(illustration: Int) = key(illustration) {
    val context = LocalContext.current
    val owner = LocalLifecycleOwner.current
    var visible by remember { mutableStateOf(false) }
    var layers by remember { mutableStateOf(emptyList<SleeveLayer>()) }
    var elapsed by remember { mutableLongStateOf(0L) }

    if (visible) {
        LaunchedEffect(owner) {
            owner.lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                if (layers.isEmpty()) {
                    layers = withContext(Dispatchers.IO) {
                        val name = context.resources.getResourceEntryName(illustration).removePrefix("sleeve_")
                        context.assets.open("$name.json").bufferedReader().use { sleeveLayers(it.readText()) }
                    }
                }
                val start = withInfiniteAnimationFrameNanos { it } - elapsed
                while (true) {
                    withInfiniteAnimationFrameNanos { frame ->
                        if (frame - start - elapsed >= 32_000_000L) elapsed = frame - start
                    }
                }
            }
        }
    }
    Canvas(Modifier.fillMaxSize().onGloballyPositioned { visible = !it.boundsInWindow().isEmpty }) {
        drawIntoCanvas {
            val canvas = it.nativeCanvas
            // Match ContentScale.Crop on the original 600 by 400 illustration.
            val scale = maxOf(size.width / 600f, size.height / 400f)
            canvas.save()
            canvas.translate((size.width - 600 * scale) / 2, (size.height - 400 * scale) / 2)
            canvas.scale(scale, scale)
            val seconds = elapsed / 1e9
            layers.forEach { layer -> layer.paint(canvas, seconds) }
            canvas.restore()
        }
    }
}

internal fun sleeveLayers(text: String): List<SleeveLayer> {
    val layers = JSONArray(text)
    return List(layers.length()) { SleeveLayer(layers.getJSONObject(it)) }
}

internal class SleeveLayer(layer: JSONObject) {
    private val shape = layer.getString("shape")
    private val duration = layer.getDouble("seconds")
    private val offset = layer.optDouble("offset", 0.0)
    private val start = layer.optDouble("start", 0.0).toFloat()
    private val sweep = layer.optDouble("sweep", 0.0).toFloat()
    private val keys = layer.getJSONArray("keys").let { frames ->
        Array(frames.length()) { i ->
            val frame = frames.getJSONArray(i)
            FloatArray(7) { frame.getDouble(it).toFloat() }
        }
    }
    private val ink = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.parseColor(layer.getString("color"))
        if (shape == "glow") {
            shader = RadialGradient(0f, 0f, 1f, color, color and 0xffffff, Shader.TileMode.CLAMP)
        } else if (shape == "arc") {
            style = Paint.Style.STROKE
            strokeCap = Paint.Cap.ROUND
            strokeWidth = layer.getDouble("width").toFloat()
        }
    }

    fun paint(canvas: Canvas, seconds: Double) {
        val phase = ((seconds / duration + offset) % 1).toFloat()
        var i = 1
        while (i < keys.lastIndex && keys[i][0] < phase) i++
        val a = keys[i - 1]
        val b = keys[i]
        val t = (phase - a[0]) / (b[0] - a[0])
        fun value(index: Int) = a[index] + t * (b[index] - a[index])

        val rx = value(3)
        val ry = value(4)
        val alpha = value(6)
        if (alpha <= 0f || rx <= 0f || ry <= 0f) return
        canvas.save()
        canvas.translate(value(1), value(2))
        canvas.rotate(value(5))
        ink.alpha = (alpha * 255).toInt()
        when (shape) {
            "glow" -> {
                canvas.scale(rx, ry)
                canvas.drawRect(-1f, -1f, 1f, 1f, ink)
            }
            "box" -> canvas.drawRect(-rx, -ry, rx, ry, ink)
            "arc" -> canvas.drawArc(-rx, -ry, rx, ry, start, sweep, false, ink)
            "ellipse" -> canvas.drawOval(-rx, -ry, rx, ry, ink)
        }
        canvas.restore()
    }
}
