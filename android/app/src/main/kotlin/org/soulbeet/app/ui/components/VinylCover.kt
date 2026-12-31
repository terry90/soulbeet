package org.soulbeet.app.ui.components

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.TileMode
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import coil.compose.AsyncImage
import coil.compose.AsyncImagePainter
import coil.decode.DataSource
import coil.request.CachePolicy
import coil.request.ImageRequest
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

/** How the covers of the catalog are loaded. */
internal data class CoverLoading(
    /** The server has copies of them. */
    val keepsCovers: Boolean = false,
    /** Without it only what is on the phone already is shown. */
    val canAsk: Boolean = true,
    val moves: Boolean = true,
)

internal val LocalCoverLoading = compositionLocalOf { CoverLoading() }

@Composable
internal fun WithCovers(keepsCovers: Boolean, offlineOnly: Boolean, content: @Composable () -> Unit) {
    val loading = CoverLoading(
        keepsCovers = keepsCovers,
        canAsk = !offlineOnly && !savesData(),
        moves = !rememberIsReducedMotionEnabled(),
    )
    CompositionLocalProvider(LocalCoverLoading provides loading, content = content)
}

/** Whether Data Saver of the phone asks for less on the network it uses now. */
@Composable
private fun savesData(): Boolean {
    val context = LocalContext.current
    val network = remember(context) { context.getSystemService(ConnectivityManager::class.java) } ?: return false
    fun isOn() = network.isActiveNetworkMetered &&
        network.restrictBackgroundStatus == ConnectivityManager.RESTRICT_BACKGROUND_STATUS_ENABLED
    var saves by remember(network) { mutableStateOf(isOn()) }
    DisposableEffect(context, network) {
        val switched = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                saves = isOn()
            }
        }
        val moved = object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(on: Network, can: NetworkCapabilities) {
                saves = isOn()
            }
        }
        val filter = IntentFilter(ConnectivityManager.ACTION_RESTRICT_BACKGROUND_CHANGED)
        ContextCompat.registerReceiver(context, switched, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        network.registerDefaultNetworkCallback(moved)
        onDispose {
            context.unregisterReceiver(switched)
            network.unregisterNetworkCallback(moved)
        }
    }
    return saves
}

private const val FADE_MS = 420
private const val GLINT_MS = 2_200
private val FadeEasing = CubicBezierEasing(0.28f, 0.04f, 0.22f, 1f)
private val GlintEasing = CubicBezierEasing(0.36f, 0.03f, 0.35f, 0.98f)

/** A record that is always there, and the [cover] over it once it is decoded. */
@Composable
internal fun VinylCover(cover: Any?, size: Dp, shape: Shape, modifier: Modifier = Modifier) {
    val loading = LocalCoverLoading.current
    // A row that is used again for another song begins with the bare record.
    key(cover) {
        var isLoading by remember { mutableStateOf(cover != null) }
        Box(modifier.size(size).clip(shape).record()) {
            if (isLoading && loading.moves && loading.canAsk) Glint()
            if (cover != null) {
                val fade = remember { Animatable(0f) }
                var shown by remember { mutableStateOf<DataSource?>(null) }
                LaunchedEffect(shown) {
                    val from = shown ?: return@LaunchedEffect
                    if (from == DataSource.MEMORY_CACHE || !loading.moves) fade.snapTo(1f)
                    else fade.animateTo(1f, tween(FADE_MS, easing = FadeEasing))
                }
                val pixels = with(LocalDensity.current) { size.roundToPx() }
                AsyncImage(
                    model = ImageRequest.Builder(LocalContext.current)
                        .data(cover)
                        .size(pixels)
                        .networkCachePolicy(if (loading.canAsk) CachePolicy.ENABLED else CachePolicy.DISABLED)
                        .build(),
                    // Its name always stands beside it.
                    contentDescription = null,
                    contentScale = ContentScale.Crop,
                    onState = { now ->
                        isLoading = now !is AsyncImagePainter.State.Success && now !is AsyncImagePainter.State.Error
                        shown = (now as? AsyncImagePainter.State.Success)?.result?.dataSource
                    },
                    modifier = Modifier.matchParentSize().graphicsLayer {
                        alpha = if (shown == DataSource.MEMORY_CACHE) 1f else fade.value
                    },
                )
            }
        }
    }
}

/** Light that goes over the record once in a while. */
@Composable
private fun Glint() {
    val way = rememberInfiniteTransition(label = "glint").animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(GLINT_MS, easing = GlintEasing)),
        label = "glint",
    )
    Box(
        Modifier.fillMaxSize().drawBehind {
            val side = size.width * 1.5f
            val left = -size.width * 0.25f + side * (-0.56f + 1.2f * way.value)
            // The band is tilted by 26 degrees.
            val along = Offset(cos(TILT), sin(TILT)) * (side / 2f)
            val middle = Offset(left + side / 2f, size.height / 2f)
            drawRect(
                Brush.linearGradient(
                    0.24f to Color.Transparent,
                    0.42f to Color(0x21F8DAFF),
                    0.48f to Color(0x51F5E1FF),
                    0.54f to Color(0x25E0C4EF),
                    0.68f to Color.Transparent,
                    start = middle - along,
                    end = middle + along,
                ),
            )
        },
    )
}

private const val TILT = (26 * PI / 180).toFloat()

private const val DISC = 0.84f
private const val LABEL = 0.34f
private const val HOLE = 0.15f

/** A black record on a violet tile. */
private fun Modifier.record() = drawWithCache {
    val side = size.minDimension
    val middle = Offset(size.width / 2f, size.height / 2f)
    val disc = side * DISC / 2f
    val label = disc * LABEL
    val tile = Brush.linearGradient(
        0f to Color(0xFF4C2B5B), 0.71f to Color(0xFF261635), 1f to Color(0xFF42244B),
        start = Offset(0f, 0f), end = Offset(size.width * 0.87f, size.height),
    )
    val light = Brush.radialGradient(
        0f to Color(0xFF674470), 0.73f to Color(0x00674470),
        center = Offset(size.width * 0.09f, 0f), radius = side * 1.3f,
    )
    val shine = Brush.sweepGradient(*ShineStops, center = middle)
    val grooves = Brush.radialGradient(
        0f to Color(0x22221B2C), 0.5f to Color(0x18DAC7EE), 0.67f to Color(0x26000000), 1f to Color.Transparent,
        center = middle, radius = disc / 8f, tileMode = TileMode.Repeated,
    )
    val edge = Brush.radialGradient(
        0.93f to Color.Transparent, 0.96f to Color(0xFF101019), 0.99f to Color(0x66A28ABC), 1f to Color.Transparent,
        center = middle, radius = disc,
    )
    val paper = Brush.linearGradient(
        0f to Color(0xFFFFD4AC), 0.42f to Color(0xFFF981CD), 1f to Color(0xFFB642A9),
        start = middle - Offset(label * 0.57f, label * 0.82f), end = middle + Offset(label * 0.57f, label * 0.82f),
    )
    val line = 1.dp.toPx()
    onDrawBehind {
        drawRect(tile)
        drawRect(light)
        drawCircle(Color(0x55000000), disc + line, middle + Offset(0f, line))
        drawCircle(shine, disc, middle)
        drawCircle(grooves, disc, middle)
        drawCircle(edge, disc, middle)
        drawCircle(paper, label, middle)
        drawCircle(Color(0x77ECB7EE), label, middle, style = Stroke(line / 2f))
        drawCircle(Color(0xFF12091C), label * HOLE, middle)
    }
}

/** The light that a record throws back, by the way round from the right. */
private val ShineStops: Array<Pair<Float, Color>> = run {
    val fromAbove = listOf(
        13f to 0xFF0B0A12, 21f to 0xFF0B0A12, 56f to 0xFF433C50, 66f to 0xFF17151E, 72f to 0xFF211F2E, 96f to 0xFF0B0A11,
        178f to 0xFF0B0A11, 212f to 0xFF262431, 235f to 0xFF51455E, 245f to 0xFF161420, 253f to 0xFF393444, 273f to 0xFF0A0911,
    )
    val stops = fromAbove.map { (degrees, color) -> (degrees + 270f) % 360f / 360f to Color(color) }.sortedBy { it.first }
    val (first, last) = stops.first() to stops.last()
    val seam = lerp(last.second, first.second, (1f - last.first) / (1f - last.first + first.first))
    arrayOf(0f to seam, *stops.toTypedArray(), 1f to seam)
}
