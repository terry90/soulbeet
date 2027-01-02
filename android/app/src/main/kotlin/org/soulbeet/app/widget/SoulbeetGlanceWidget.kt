package org.soulbeet.app.widget

import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Shader
import android.graphics.Typeface
import android.net.Uri
import android.os.Build
import android.util.TypedValue
import androidx.annotation.DrawableRes
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.soulbeet.app.SoulbeetApplication
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.datastore.preferences.core.Preferences
import androidx.glance.ColorFilter
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.Image
import androidx.glance.ImageProvider
import androidx.glance.LocalSize
import androidx.glance.action.Action
import androidx.glance.action.actionParametersOf
import androidx.glance.action.clickable
import androidx.glance.appwidget.CircularProgressIndicator
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.SizeMode
import androidx.glance.appwidget.action.actionRunCallback
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.appwidget.cornerRadius
import androidx.glance.appwidget.provideContent
import androidx.glance.background
import androidx.glance.currentState
import androidx.glance.layout.Alignment
import androidx.glance.layout.Box
import androidx.glance.layout.Column
import androidx.glance.layout.ContentScale
import androidx.glance.layout.Row
import androidx.glance.layout.Spacer
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.fillMaxWidth
import androidx.glance.layout.height
import androidx.glance.layout.padding
import androidx.glance.layout.size
import androidx.glance.layout.width
import androidx.glance.semantics.contentDescription
import androidx.glance.semantics.semantics
import androidx.glance.state.GlanceStateDefinition
import androidx.glance.state.PreferencesGlanceStateDefinition
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextStyle
import androidx.glance.unit.ColorProvider
import org.soulbeet.app.MainActivity
import org.soulbeet.app.LONGEST_NAME
import org.soulbeet.app.R
import org.soulbeet.app.SHORTEST_NAME
import org.soulbeet.app.playsThere
import org.soulbeet.app.shortName
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.app.theme.BeetCrimson
import org.soulbeet.app.theme.BeetLeafSurface
import org.soulbeet.media.FailureAction
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.R as MediaR
import kotlin.math.ceil
import kotlin.math.roundToInt

/** The margins, the cover with its gap, and Next with the gap before it. */
private const val WIDGET_EDGES_DP = 20
private const val WIDGET_COVER_DP = 58
private const val WIDGET_NEXT_DP = 46

/** The buttons with the gap above and the edge below them. */
private const val WIDGET_ROW_DP = 54

/** The icon of the device and the bars, each with its gap. */
private const val WIDGET_MARKS_DP = 38

private val WidgetBgSurface = Color(0xFF1C0D2E)
private val WidgetArtBg = Color(0xFF26133D)
private val WidgetLeafSolid = Color(0xFF00E58D)
private val WidgetLeafText = Color(0xFF5CFFB8)
private val WidgetLeafSurface = BeetLeafSurface
private val WidgetAccentText = Color(0xFFF472F4)
private val WidgetAccentSurface = Color(0xFF3A124C)
private val WidgetTextPrimary = Color(0xFFF6F2FB)
private val WidgetTextSecondary = Color(0xFFCBB8E2)
private val WidgetCrimsonText = BeetCrimson
private val WidgetLeafInk = Color(0xFF041F13)

/** Android cuts the corners of a view from 12 on. Before, a picture of the shape lies behind it. */
private val cutsCorners = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S

private enum class Corners(val radius: Dp, @DrawableRes val shape: Int) {
    WIDGET(20.dp, R.drawable.widget_corners_20),
    COVER(10.dp, R.drawable.widget_corners_10),
    ROUND(99.dp, R.drawable.widget_round),
}

private fun GlanceModifier.filled(color: Color, corners: Corners): GlanceModifier =
    if (cutsCorners) {
        cornerRadius(corners.radius).background(ColorProvider(color))
    } else {
        // The white shape would show through a tint that is not solid.
        val solid = color.compositeOver(WidgetBgSurface)
        background(ImageProvider(corners.shape), colorFilter = ColorFilter.tint(ColorProvider(solid)))
    }

/** The middle of the cover with its corners cut. */
private fun Bitmap.cut(edge: Int, radius: Float): Bitmap {
    val scale = edge.toFloat() / minOf(width, height)
    val middle = Matrix().apply {
        setScale(scale, scale)
        postTranslate((edge - width * scale) / 2, (edge - height * scale) / 2)
    }
    val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
    paint.shader = BitmapShader(this, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP).apply { setLocalMatrix(middle) }
    return Bitmap.createBitmap(edge, edge, Bitmap.Config.ARGB_8888).also {
        Canvas(it).drawRoundRect(0f, 0f, edge.toFloat(), edge.toFloat(), radius, radius, paint)
    }
}

/**
 * Compact 4x2 Refined Midnight Studio Glance widget with downsampled artwork, Play/Pause, Next,
 * 1-tap Keep, or Drop and Keep, (Discovery) or the heart (Library), and deep-link to Now Playing.
 */
class SoulbeetGlanceWidget : GlanceAppWidget() {

    override val stateDefinition: GlanceStateDefinition<Preferences> =
        PreferencesGlanceStateDefinition

    // The word on the Retry button depends on the width, also after the widget was resized.
    override val sizeMode: SizeMode = SizeMode.Exact

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val localizedContext = LocalizedContext.wrap(context, LocalizedContext.readSavedLocaleTag(context))
        provideContent {
            val prefs = currentState<Preferences>()
            val snapshot = SoulbeetWidgetPrefs.readSnapshot(prefs)
            SoulbeetWidgetContent(
                context = localizedContext,
                snapshot = snapshot,
                widthDp = LocalSize.current.width.value.toInt(),
            )
        }
    }
}

class SoulbeetGlanceWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = SoulbeetGlanceWidget()

    override fun onEnabled(context: Context) {
        super.onEnabled(context)
        triggerOneShotSnapshotPush(context)
    }

    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray,
    ) {
        super.onUpdate(context, appWidgetManager, appWidgetIds)
        triggerOneShotSnapshotPush(context)
    }

    private fun triggerOneShotSnapshotPush(context: Context) {
        val appContext = context.applicationContext ?: context
        val scope = (appContext as? SoulbeetApplication)?.appScope
            ?: CoroutineScope(SupervisorJob() + Dispatchers.IO)
        scope.launch(Dispatchers.IO) {
            SoulbeetWidgetUpdater.pushCurrentStateOnce(appContext)
        }
    }
}

/** Opens the player, or the app when nothing plays. */
internal fun openPlayerIntent(context: Context, hasSong: Boolean) = Intent(context, MainActivity::class.java).apply {
    action = Intent.ACTION_VIEW
    data = Uri.parse(if (hasSong) "soulbeet://now-playing" else "soulbeet://")
    flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
}

@Composable
internal fun SoulbeetWidgetContent(
    context: Context,
    snapshot: WidgetPlaybackSnapshot,
    widthDp: Int,
) {
    SideEffect { SoulbeetWidgetUpdater.drawn(snapshot) }
    val openAction = actionStartActivity(openPlayerIntent(context, hasSong = snapshot.trackId.isNotBlank()))
    val signedOut = !snapshot.isSignedIn && snapshot.trackId.isBlank()

    Box(
        modifier = GlanceModifier
            .fillMaxSize()
            .filled(WidgetBgSurface, Corners.WIDGET)
            .padding(if (signedOut) 10.dp else 0.dp),
        contentAlignment = Alignment.Center,
    ) {
        if (signedOut) {
            Row(
                modifier = GlanceModifier
                    .fillMaxSize()
                    .clickable(openAction),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = GlanceModifier
                        .size(46.dp)
                        .filled(WidgetArtBg, Corners.COVER),
                    contentAlignment = Alignment.Center,
                ) {
                    Image(
                        provider = ImageProvider(R.drawable.ic_launcher_foreground),
                        contentDescription = context.getString(R.string.app_name),
                        modifier = GlanceModifier.size(34.dp),
                    )
                }
                Spacer(GlanceModifier.width(12.dp))
                Column(modifier = GlanceModifier.defaultWeight()) {
                    Text(
                        text = context.getString(R.string.android_widget_sign_in_title),
                        style = TextStyle(
                            color = ColorProvider(WidgetTextPrimary),
                            fontSize = 15.sp,
                            fontWeight = FontWeight.Bold,
                        ),
                        maxLines = 1,
                    )
                    Spacer(GlanceModifier.height(2.dp))
                    Text(
                        text = context.getString(R.string.android_widget_sign_in_sub),
                        style = TextStyle(
                            color = ColorProvider(WidgetTextSecondary),
                            fontSize = 12.sp,
                        ),
                        maxLines = 1,
                    )
                }
            }
        } else {
            val artBitmap = SoulbeetWidgetUpdater.loadDownsampledCoverBitmap(snapshot.coverArtPath)?.let {
                val density = context.resources.displayMetrics.density
                if (cutsCorners) it else it.cut((46 * density).roundToInt(), Corners.COVER.radius.value * density)
            }
            val hasTrack = snapshot.trackId.isNotBlank() || snapshot.title.isNotBlank()
            val displayTitle = if (hasTrack) {
                snapshot.title.ifBlank { context.getString(R.string.app_name) }
            } else {
                context.getString(R.string.android_widget_ready_to_play)
            }
            val notice = snapshot.notice
            // Another device without music has nothing to play. This phone goes on with its last queue.
            val canPlay = hasTrack || notice != null || snapshot.deviceName.isBlank()
            val displaySubtitle = if (snapshot.notReached) {
                context.getString(R.string.android_widget_not_reached)
            } else if (notice != null) {
                context.getString(notice.label)
            } else if (hasTrack) {
                snapshot.artist.ifBlank { context.getString(R.string.android_widget_your_library) }
            } else {
                context.getString(R.string.android_widget_tap_play_resume)
            }

            Column(
                modifier = GlanceModifier.fillMaxSize(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    modifier = GlanceModifier
                        .fillMaxWidth()
                        .defaultWeight()
                        .clickable(openAction)
                        .padding(start = 10.dp, top = 10.dp, end = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = GlanceModifier
                            .size(46.dp)
                            .filled(WidgetArtBg, Corners.COVER),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (artBitmap != null) {
                            Image(
                                provider = ImageProvider(artBitmap),
                                contentDescription = displayTitle,
                                contentScale = ContentScale.Crop,
                                modifier = GlanceModifier
                                    .size(46.dp)
                                    .cornerRadius(Corners.COVER.radius),
                            )
                        } else {
                            Image(
                                provider = ImageProvider(R.drawable.ic_launcher_foreground),
                                contentDescription = context.getString(R.string.app_name),
                                modifier = GlanceModifier.size(34.dp),
                            )
                        }
                    }

                    Spacer(GlanceModifier.width(12.dp))

                    Column(modifier = GlanceModifier.defaultWeight()) {
                        Row(
                            modifier = GlanceModifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = displayTitle,
                                style = TextStyle(
                                    color = ColorProvider(WidgetTextPrimary),
                                    fontSize = 15.sp,
                                    fontWeight = FontWeight.Bold,
                                ),
                                maxLines = 1,
                                modifier = GlanceModifier.defaultWeight(),
                            )
                            if (snapshot.sleepTimerBadge.isNotBlank()) {
                                Spacer(GlanceModifier.width(6.dp))
                                Box(
                                    modifier = GlanceModifier
                                        .filled(WidgetAccentSurface, Corners.ROUND)
                                        .padding(horizontal = 6.dp, vertical = 2.dp),
                                ) {
                                    Text(
                                        text = snapshot.sleepTimerBadge,
                                        style = TextStyle(
                                            color = ColorProvider(WidgetAccentText),
                                            fontSize = 10.sp,
                                            fontWeight = FontWeight.Medium,
                                        ),
                                        maxLines = 1,
                                    )
                                }
                            }
                        }
                        Spacer(GlanceModifier.height(2.dp))
                        if (snapshot.deviceName.isNotBlank() && notice == null && !snapshot.notReached) {
                            WidgetPlace(context, snapshot, hasTrack, widthDp - WIDGET_EDGES_DP - WIDGET_COVER_DP)
                        } else Text(
                            text = displaySubtitle,
                            style = TextStyle(
                                color = ColorProvider(
                                    if (snapshot.notReached || notice is PlaybackNotice.Failed) {
                                        WidgetCrimsonText
                                    } else {
                                        WidgetTextSecondary
                                    },
                                ),
                                fontSize = 12.sp,
                            ),
                            maxLines = 1,
                            modifier = GlanceModifier.semantics {
                                contentDescription = when {
                                    snapshot.notReached && snapshot.deviceName.isNotBlank() ->
                                        context.getString(R.string.player_connect_not_reached, snapshot.deviceName)
                                    snapshot.notReached || notice == null -> displaySubtitle
                                    else -> context.getString(notice.detail)
                                }
                            },
                        )
                    }
                }

                Row(
                    modifier = GlanceModifier.fillMaxWidth().height(WIDGET_ROW_DP.dp).padding(end = 10.dp),
                ) {
                    var middleDp = widthDp - WIDGET_EDGES_DP - WIDGET_NEXT_DP
                    if (hasTrack) {
                        val word = decisionWord(context, snapshot)
                        middleDp -= if (word == null) 84 else 41 + textWidthDp(context, word, 12f)
                        WidgetDecisions(context, snapshot, word)
                    } else {
                        Spacer(GlanceModifier.width(10.dp))
                    }

                    Spacer(GlanceModifier.defaultWeight())

                    if (canPlay) {
                        Box(GlanceModifier.padding(top = 6.dp)) {
                            WidgetPlayButton(context, snapshot, middleDp, openAction)
                        }
                    }

                    Spacer(GlanceModifier.width(8.dp))

                    // Next track. Without a song only its place is left.
                    if (!hasTrack) Spacer(GlanceModifier.width(38.dp)) else Box(GlanceModifier.padding(top = 6.dp)) {
                        val shown = actionParametersOf(WidgetSong.TRACK_ID to snapshot.trackId)
                        Box(
                            modifier = GlanceModifier
                                .size(38.dp)
                                .filled(WidgetArtBg, Corners.ROUND)
                                .clickable(actionRunCallback<WidgetNextAction>(shown), R.drawable.widget_round_press),
                            contentAlignment = Alignment.Center,
                        ) {
                            Image(
                                provider = ImageProvider(R.drawable.ic_widget_next),
                                contentDescription = context.getString(R.string.android_player_next_cd),
                                modifier = GlanceModifier.size(18.dp),
                            )
                        }
                    }
                }
            }
        }
    }
}

/** Where the song plays, in the line of the artist. A failure takes the same line while it lasts. */
@Composable
private fun WidgetPlace(context: Context, snapshot: WidgetPlaybackSnapshot, hasMusic: Boolean, roomDp: Int) {
    fun says(name: String) = context.resources.playsThere(name, snapshot.isPlaying, snapshot.deviceAway, hasMusic)
    val icon = when (snapshot.devicePlatform) {
        FfiDevicePlatform.DESKTOP -> R.drawable.ic_device_computer
        FfiDevicePlatform.WEB -> R.drawable.ic_device_browser
        FfiDevicePlatform.ANDROID -> R.drawable.ic_device_phone
        FfiDevicePlatform.ANDROID_AUTO -> R.drawable.ic_device_car
    }
    // The name gives way, never its number or a word of the sentence.
    val names = (LONGEST_NAME downTo SHORTEST_NAME).asSequence().map { shortName(snapshot.deviceName, it) }
    val line = names.map(::says).firstOrNull { textWidthDp(context, it, 12f) <= roomDp - WIDGET_MARKS_DP }
        ?: says(shortName(snapshot.deviceName))
    Row(
        modifier = GlanceModifier.fillMaxWidth().semantics { contentDescription = says(snapshot.deviceName) },
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Image(provider = ImageProvider(icon), contentDescription = null, modifier = GlanceModifier.size(14.dp))
        Spacer(GlanceModifier.width(6.dp))
        Image(ImageProvider(R.drawable.ic_widget_bars), contentDescription = null, modifier = GlanceModifier.size(12.dp))
        Spacer(GlanceModifier.width(6.dp))
        Text(
            text = line,
            style = TextStyle(color = ColorProvider(WidgetLeafText), fontSize = 12.sp, fontWeight = FontWeight.Medium),
            maxLines = 1,
        )
    }
}

/** The word of the one button, or null where two circles stand: beside Drop there is no room for a word. */
private fun decisionWord(context: Context, snapshot: WidgetPlaybackSnapshot): String? = when {
    snapshot.isPendingDiscovery -> if (snapshot.offersDrop) null else context.getString(R.string.player_keep)
    snapshot.isStarred -> context.getString(R.string.android_widget_starred)
    else -> context.getString(R.string.android_widget_star)
}

/**
 * Keep, or Drop and Keep, for a Discovery song. The heart for a song of the library. The free edge
 * of the widget and the gap above the row belong to the targets.
 */
@Composable
private fun WidgetDecisions(context: Context, snapshot: WidgetPlaybackSnapshot, word: String?) {
    val shown = actionParametersOf(
        WidgetSong.TRACK_ID to snapshot.trackId,
        WidgetSong.PENDING to snapshot.isPendingDiscovery,
        WidgetSong.STARRED to snapshot.isStarred,
        WidgetSong.SEASONAL to snapshot.isSeasonal,
    )
    if (word == null) {
        WidgetCircle(
            icon = MediaR.drawable.ic_soulbeet_thumb_down,
            name = context.getString(R.string.player_drop),
            tint = WidgetCrimsonText,
            fill = WidgetArtBg,
            onClick = actionRunCallback<WidgetDropAction>(shown),
            target = GlanceModifier.width(52.dp).padding(start = 10.dp, end = 4.dp),
        )
        WidgetCircle(
            icon = MediaR.drawable.ic_soulbeet_keep,
            name = context.getString(R.string.player_keep),
            tint = WidgetLeafText,
            fill = WidgetLeafSurface,
            onClick = actionRunCallback<WidgetContextAction>(shown),
            target = GlanceModifier.width(48.dp).padding(start = 4.dp, end = 6.dp),
        )
        return
    }

    val (icon, tint) = when {
        snapshot.isPendingDiscovery -> MediaR.drawable.ic_soulbeet_keep to WidgetLeafText
        snapshot.isStarred -> MediaR.drawable.ic_soulbeet_heart_filled to WidgetAccentText
        else -> MediaR.drawable.ic_soulbeet_heart_outline to WidgetTextSecondary
    }
    Box(
        modifier = GlanceModifier
            .height(WIDGET_ROW_DP.dp)
            .clickable(actionRunCallback<WidgetContextAction>(shown))
            .padding(start = 10.dp, top = 6.dp, end = 4.dp, bottom = 10.dp),
    ) {
        Row(
            modifier = GlanceModifier
                .height(38.dp)
                .filled(if (snapshot.isPendingDiscovery) WidgetLeafSurface else WidgetArtBg, Corners.ROUND)
                .padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Image(
                provider = ImageProvider(icon),
                contentDescription =
                    if (snapshot.isSeasonal && !snapshot.isStarred) context.getString(R.string.player_favorite_and_add) else word,
                colorFilter = ColorFilter.tint(ColorProvider(tint)),
                modifier = GlanceModifier.size(16.dp),
            )
            Spacer(GlanceModifier.width(5.dp))
            Text(
                text = word,
                style = TextStyle(
                    color = ColorProvider(tint),
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Medium,
                ),
                maxLines = 1,
            )
        }
    }
}

@Composable
private fun WidgetCircle(
    icon: Int,
    name: String,
    tint: Color,
    fill: Color,
    onClick: Action,
    target: GlanceModifier,
) {
    Column(modifier = target.height(WIDGET_ROW_DP.dp).clickable(onClick)) {
        Spacer(GlanceModifier.height(6.dp))
        Box(
            modifier = GlanceModifier.size(38.dp).filled(fill, Corners.ROUND),
            contentAlignment = Alignment.Center,
        ) {
            Image(
                provider = ImageProvider(icon),
                contentDescription = name,
                colorFilter = ColorFilter.tint(ColorProvider(tint)),
                modifier = GlanceModifier.size(18.dp),
            )
        }
    }
}

/** Play and Pause, or what helps when the song does not load. It grows to the left only. */
@Composable
private fun WidgetPlayButton(
    context: Context,
    snapshot: WidgetPlaybackSnapshot,
    middleDp: Int,
    openAction: Action,
) {
    val notice = snapshot.notice
    val failure = (notice as? PlaybackNotice.Failed)?.cause
    val waiting = notice == PlaybackNotice.Retrying
    val stuck = failure != null && failure.action == null
    val button = GlanceModifier.height(38.dp)
        .filled(if (stuck) WidgetLeafSolid.copy(alpha = 0.5f) else WidgetLeafSolid, Corners.ROUND)
    if (waiting || failure?.action == FailureAction.RETRY) {
        val word = context.getString(MediaR.string.errors_retry)
        val pill = 48 + textWidthDp(context, word, 13f) <= middleDp
        val name = when {
            waiting -> context.getString(R.string.android_player_pause_cd)
            snapshot.title.isNotBlank() -> context.getString(MediaR.string.player_retry_song, snapshot.title)
            else -> word
        }
        Row(
            modifier = button
                .clickable(
                    actionRunCallback<WidgetRetryAction>(actionParametersOf(WidgetSong.PLAYING to waiting)),
                    R.drawable.widget_round_press,
                )
                .padding(horizontal = if (pill) 12.dp else 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (waiting) {
                CircularProgressIndicator(
                    color = ColorProvider(WidgetLeafInk),
                    modifier = GlanceModifier.size(18.dp).semantics { contentDescription = name },
                )
            } else {
                Image(
                    provider = ImageProvider(R.drawable.ic_widget_retry),
                    contentDescription = name,
                    modifier = GlanceModifier.size(18.dp),
                )
            }
            if (pill) {
                Spacer(GlanceModifier.width(6.dp))
                Text(
                    text = word,
                    style = TextStyle(
                        color = ColorProvider(WidgetLeafInk),
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                    ),
                    maxLines = 1,
                )
            }
        }
        return
    }

    val pause = snapshot.isPlaying || notice == PlaybackNotice.Trying
    val (icon, name) = when (failure?.action) {
        FailureAction.GO_ONLINE -> R.drawable.ic_widget_cloud_off to MediaR.string.player_go_online
        else -> if (pause) {
            R.drawable.ic_widget_pause to R.string.android_player_pause_cd
        } else {
            R.drawable.ic_widget_play to R.string.android_player_play_cd
        }
    }
    Box(
        modifier = button.width(38.dp).run {
            when {
                failure == null -> clickable(
                    actionRunCallback<WidgetPlayPauseAction>(actionParametersOf(WidgetSong.PLAYING to pause)),
                    R.drawable.widget_round_press,
                )
                stuck -> this
                // Going online happens in the app.
                else -> clickable(openAction, R.drawable.widget_round_press)
            }
        },
        contentAlignment = Alignment.Center,
    ) {
        Image(
            provider = ImageProvider(icon),
            contentDescription = context.getString(name),
            modifier = GlanceModifier.size(20.dp),
        )
    }
}

private fun textWidthDp(context: Context, text: String, sizeSp: Float): Int {
    val metrics = context.resources.displayMetrics
    val paint = Paint().apply {
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        textSize = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, sizeSp, metrics)
    }
    return ceil(paint.measureText(text) / metrics.density).toInt()
}
