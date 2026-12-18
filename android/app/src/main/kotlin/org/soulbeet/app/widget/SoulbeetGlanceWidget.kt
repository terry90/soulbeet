package org.soulbeet.app.widget

import android.appwidget.AppWidgetManager
import android.content.Context
import android.content.Intent
import android.net.Uri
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
import androidx.glance.action.clickable
import androidx.glance.appwidget.GlanceAppWidget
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
import androidx.glance.state.GlanceStateDefinition
import androidx.glance.state.PreferencesGlanceStateDefinition
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextStyle
import androidx.glance.unit.ColorProvider
import org.soulbeet.app.MainActivity
import org.soulbeet.app.R
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.R as MediaR

private val WidgetBgSurface = Color(0xFF1C0D2E)
private val WidgetArtBg = Color(0xFF26133D)
private val WidgetLeafSolid = Color(0xFF00E58D)
private val WidgetLeafText = Color(0xFF5CFFB8)
private val WidgetAccentText = Color(0xFFF472F4)
private val WidgetAccentSurface = Color(0xFF3A124C)
private val WidgetGold = Color(0xFFFFD166)
private val WidgetTextPrimary = Color(0xFFF6F2FB)
private val WidgetTextSecondary = Color(0xFFCBB8E2)
private val WidgetTextMuted = Color(0xFF9C86B8)

/**
 * Compact 4x2 Refined Midnight Studio Glance widget with downsampled artwork, Play/Pause, Next,
 * 1-tap Keep (Discovery) or Star (Library), and deep-link to Now Playing.
 */
class SoulbeetGlanceWidget : GlanceAppWidget() {

    override val stateDefinition: GlanceStateDefinition<Preferences> =
        PreferencesGlanceStateDefinition

    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val localizedContext = LocalizedContext.wrap(context, LocalizedContext.readSavedLocaleTag(context))
        provideContent {
            val prefs = currentState<Preferences>()
            val snapshot = SoulbeetWidgetPrefs.readSnapshot(prefs)
            SoulbeetWidgetContent(context = localizedContext, snapshot = snapshot)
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
private fun SoulbeetWidgetContent(
    context: Context,
    snapshot: WidgetPlaybackSnapshot,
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
            val displaySubtitle = if (hasTrack) {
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
                                color = ColorProvider(WidgetTextSecondary),
                                fontSize = 12.sp,
                            ),
                            maxLines = 1,
                        )
                    }
                }

                Spacer(GlanceModifier.height(6.dp))

                Row(
                    modifier = GlanceModifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    // 1-tap Keep (Discovery) or Star/Unstar (Library)
                    if (hasTrack) {
                        val contextIcon = when {
                            snapshot.isPendingDiscovery -> MediaR.drawable.ic_soulbeet_keep
                            snapshot.isStarred -> MediaR.drawable.ic_soulbeet_star_filled
                            else -> MediaR.drawable.ic_soulbeet_star_outline
                        }
                        val contextTint = when {
                            snapshot.isPendingDiscovery -> WidgetLeafText
                            snapshot.isStarred -> WidgetGold
                            else -> WidgetTextMuted
                        }
                        val contextLabel = when {
                            snapshot.isPendingDiscovery -> context.getString(R.string.android_curation_keep)
                            snapshot.isStarred -> context.getString(R.string.android_widget_starred)
                            else -> context.getString(R.string.android_widget_star)
                        }
                        Row(
                            modifier = GlanceModifier
                                .height(38.dp)
                                .cornerRadius(99.dp)
                                .background(ColorProvider(WidgetArtBg))
                                .clickable(actionRunCallback<WidgetContextAction>())
                                .padding(horizontal = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Image(
                                provider = ImageProvider(contextIcon),
                                contentDescription = contextLabel,
                                colorFilter = ColorFilter.tint(ColorProvider(contextTint)),
                                modifier = GlanceModifier.size(16.dp),
                            )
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

                    Spacer(GlanceModifier.defaultWeight())

                    // Play / Pause pill
                    Box(
                        modifier = GlanceModifier
                            .size(38.dp)
                            .cornerRadius(99.dp)
                            .background(ColorProvider(WidgetLeafSolid))
                            .clickable(actionRunCallback<WidgetPlayPauseAction>()),
                        contentAlignment = Alignment.Center,
                    ) {
                        Image(
                            provider = ImageProvider(
                                if (snapshot.isPlaying) R.drawable.ic_widget_pause else R.drawable.ic_widget_play,
                            ),
                            contentDescription = if (snapshot.isPlaying) {
                                context.getString(R.string.android_player_pause_cd)
                            } else {
                                context.getString(R.string.android_player_play_cd)
                            },
                            modifier = GlanceModifier.size(20.dp),
                        )
                    }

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
