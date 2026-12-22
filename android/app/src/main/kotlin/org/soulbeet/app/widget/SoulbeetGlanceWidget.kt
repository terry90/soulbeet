package org.soulbeet.app.widget

import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.graphics.Paint
import android.graphics.Typeface
import android.net.Uri
import android.util.TypedValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.soulbeet.app.SoulbeetApplication
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.datastore.preferences.core.Preferences
import androidx.glance.ColorFilter
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.Image
import androidx.glance.ImageProvider
import androidx.glance.action.Action
import androidx.glance.action.clickable
import androidx.glance.appwidget.CircularProgressIndicator
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetManager
import androidx.glance.appwidget.GlanceAppWidgetReceiver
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
import org.soulbeet.app.R
import org.soulbeet.app.theme.BeetCrimson
import org.soulbeet.media.FailureAction
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.R as MediaR
import kotlin.math.ceil

/** The margins, and Next with the gap before it. */
private const val WIDGET_EDGES_DP = 20
private const val WIDGET_NEXT_DP = 46

private val WidgetBgSurface = Color(0xFF1C0D2E)
private val WidgetArtBg = Color(0xFF26133D)
private val WidgetLeafSolid = Color(0xFF00E58D)
private val WidgetLeafText = Color(0xFF5CFFB8)
private val WidgetAccentText = Color(0xFFF472F4)
private val WidgetAccentSurface = Color(0xFF3A124C)
private val WidgetTextPrimary = Color(0xFFF6F2FB)
private val WidgetTextSecondary = Color(0xFFCBB8E2)
private val WidgetTextMuted = Color(0xFF9C86B8)
private val WidgetCrimsonText = BeetCrimson
private val WidgetLeafInk = Color(0xFF041F13)

/**
 * Compact 4x2 Refined Midnight Studio Glance widget with downsampled artwork, Play/Pause, Next,
 * 1-tap Keep (Discovery) or Star (Library), and deep-link to Now Playing.
 */
class SoulbeetGlanceWidget : GlanceAppWidget() {

    override val stateDefinition: GlanceStateDefinition<Preferences> =
        PreferencesGlanceStateDefinition

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val localizedContext = LocalizedContext.wrap(context, LocalizedContext.readSavedLocaleTag(context))
        val widthDp = AppWidgetManager.getInstance(context)
            .getAppWidgetOptions(GlanceAppWidgetManager(context).getAppWidgetId(id))
            .getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH)
        provideContent {
            val prefs = currentState<Preferences>()
            val snapshot = SoulbeetWidgetPrefs.readSnapshot(prefs)
            SoulbeetWidgetContent(context = localizedContext, snapshot = snapshot, widthDp = widthDp)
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

@Composable
internal fun SoulbeetWidgetContent(
    context: Context,
    snapshot: WidgetPlaybackSnapshot,
    widthDp: Int,
) {
    val openAppIntent = Intent(context, MainActivity::class.java).apply {
        action = Intent.ACTION_VIEW
        data = Uri.parse(
            if (snapshot.trackId.isNotBlank()) "soulbeet://now-playing" else "soulbeet://",
        )
        flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
    }
    val openAction = actionStartActivity(openAppIntent)

    Box(
        modifier = GlanceModifier
            .fillMaxSize()
            .cornerRadius(20.dp)
            .background(ColorProvider(WidgetBgSurface))
            .padding(10.dp),
        contentAlignment = Alignment.Center,
    ) {
        if (!snapshot.isSignedIn && snapshot.trackId.isBlank()) {
            Row(
                modifier = GlanceModifier
                    .fillMaxSize()
                    .clickable(openAction),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = GlanceModifier
                        .size(46.dp)
                        .cornerRadius(10.dp)
                        .background(ColorProvider(WidgetArtBg)),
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
            val artBitmap = SoulbeetWidgetUpdater.loadDownsampledCoverBitmap(snapshot.coverArtPath)
            val hasTrack = snapshot.trackId.isNotBlank() || snapshot.title.isNotBlank()
            val displayTitle = if (hasTrack) {
                snapshot.title.ifBlank { context.getString(R.string.app_name) }
            } else {
                context.getString(R.string.android_widget_ready_to_play)
            }
            val notice = snapshot.notice
            val displaySubtitle = if (notice != null) {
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
                        .clickable(openAction),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = GlanceModifier
                            .size(46.dp)
                            .cornerRadius(10.dp)
                            .background(ColorProvider(WidgetArtBg)),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (artBitmap != null) {
                            Image(
                                provider = ImageProvider(artBitmap),
                                contentDescription = displayTitle,
                                contentScale = ContentScale.Crop,
                                modifier = GlanceModifier
                                    .size(46.dp)
                                    .cornerRadius(10.dp),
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
                                        .cornerRadius(99.dp)
                                        .background(ColorProvider(WidgetAccentSurface))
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
                        Text(
                            text = displaySubtitle,
                            style = TextStyle(
                                color = ColorProvider(
                                    if (notice is PlaybackNotice.Failed) WidgetCrimsonText else WidgetTextSecondary,
                                ),
                                fontSize = 12.sp,
                            ),
                            maxLines = 1,
                            modifier = GlanceModifier.semantics {
                                contentDescription = notice?.let { context.getString(it.detail) } ?: displaySubtitle
                            },
                        )
                    }
                }

                Spacer(GlanceModifier.height(6.dp))

                Row(
                    modifier = GlanceModifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    // 1-tap Keep (Discovery) or the heart (Library)
                    var middleDp = widthDp - WIDGET_EDGES_DP - WIDGET_NEXT_DP
                    if (hasTrack) {
                        val contextIcon = when {
                            snapshot.isPendingDiscovery -> MediaR.drawable.ic_soulbeet_keep
                            snapshot.isStarred -> MediaR.drawable.ic_soulbeet_heart_filled
                            else -> MediaR.drawable.ic_soulbeet_heart_outline
                        }
                        val contextTint = when {
                            snapshot.isPendingDiscovery -> WidgetLeafText
                            snapshot.isStarred -> WidgetAccentText
                            else -> WidgetTextMuted
                        }
                        val contextLabel = when {
                            snapshot.isPendingDiscovery -> context.getString(R.string.android_curation_keep)
                            snapshot.isStarred -> context.getString(R.string.android_widget_starred)
                            else -> context.getString(R.string.android_widget_star)
                        }
                        val worded = snapshot.isPendingDiscovery || heartWordsFit(context, middleDp)
                        middleDp -= if (worded) 41 + textWidthDp(context, contextLabel, 12f) else 38
                        val pill = GlanceModifier
                            .height(38.dp)
                            .cornerRadius(99.dp)
                            .background(ColorProvider(WidgetArtBg))
                            .clickable(actionRunCallback<WidgetContextAction>())
                        Row(
                            modifier = if (worded) pill.padding(horizontal = 10.dp) else pill.width(38.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Image(
                                provider = ImageProvider(contextIcon),
                                contentDescription = contextLabel,
                                colorFilter = ColorFilter.tint(ColorProvider(contextTint)),
                                modifier = GlanceModifier.size(if (worded) 16.dp else 18.dp),
                            )
                            if (worded) {
                                Spacer(GlanceModifier.width(5.dp))
                                Text(
                                    text = contextLabel,
                                    style = TextStyle(
                                        color = ColorProvider(contextTint),
                                        fontSize = 12.sp,
                                        fontWeight = FontWeight.Medium,
                                    ),
                                    maxLines = 1,
                                )
                            }
                        }
                    }

                    Spacer(GlanceModifier.defaultWeight())

                    WidgetPlayButton(context, snapshot, middleDp, openAction)

                    Spacer(GlanceModifier.width(8.dp))

                    // Next track
                    Box(
                        modifier = GlanceModifier
                            .size(38.dp)
                            .cornerRadius(99.dp)
                            .background(ColorProvider(WidgetArtBg))
                            .clickable(actionRunCallback<WidgetNextAction>()),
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
    val button = GlanceModifier.height(38.dp).cornerRadius(99.dp)
        .background(ColorProvider(if (stuck) WidgetLeafSolid.copy(alpha = 0.5f) else WidgetLeafSolid))
    if (waiting || failure?.action == FailureAction.RETRY) {
        val word = context.getString(MediaR.string.errors_retry)
        val pill = retryWidthDp(context) <= middleDp
        val name = when {
            waiting -> context.getString(MediaR.string.player_retrying)
            snapshot.title.isNotBlank() -> context.getString(MediaR.string.player_retry_song, snapshot.title)
            else -> word
        }
        Row(
            modifier = button
                .clickable(actionRunCallback<WidgetRetryAction>())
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
        FailureAction.OPEN_SETTINGS -> R.drawable.ic_widget_settings to MediaR.string.search_open_settings
        else -> if (pause) {
            R.drawable.ic_widget_pause to R.string.android_player_pause_cd
        } else {
            R.drawable.ic_widget_play to R.string.android_player_play_cd
        }
    }
    Box(
        modifier = button.width(38.dp).run {
            when {
                failure == null -> clickable(actionRunCallback<WidgetPlayPauseAction>())
                stuck -> this
                // Going online and opening Settings happen in the app.
                else -> clickable(openAction)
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

/** Retry with its word. */
private fun retryWidthDp(context: Context): Int =
    48 + textWidthDp(context, context.getString(MediaR.string.errors_retry), 13f)

/** Whether both names of the heart leave Retry its word, so the heart looks the same whatever happens. */
private fun heartWordsFit(context: Context, middleDp: Int): Boolean {
    val name = listOf(R.string.android_widget_star, R.string.android_widget_starred)
        .maxOf { textWidthDp(context, context.getString(it), 12f) }
    return 41 + name + 8 + retryWidthDp(context) <= middleDp
}

private fun textWidthDp(context: Context, text: String, sizeSp: Float): Int {
    val metrics = context.resources.displayMetrics
    val paint = Paint().apply {
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        textSize = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, sizeSp, metrics)
    }
    return ceil(paint.measureText(text) / metrics.density).toInt()
}
