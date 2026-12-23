package org.soulbeet.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.outlined.CloudDone
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.FileDownload
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.PinDownloadProgress
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.PinDownloadPhase

private val Height = 48.dp
private val Between = 8.dp
private val SongRow = 64.dp

private val Sides = 16.dp
private val IconAndSpace = 18.dp + 8.dp

/**
 * Play, Shuffle, [offline] and the dots of an album, a playlist or a mix, always on one line. Shuffle
 * becomes a circle where the words have no room, and where that is not enough Play drops its icon.
 */
@Composable
fun CollectionActions(
    /** Something here can be played. */
    enabled: Boolean,
    onPlay: () -> Unit,
    onShuffle: () -> Unit,
    modifier: Modifier = Modifier,
    offline: (@Composable () -> Unit)? = null,
    dots: (@Composable () -> Unit)? = null,
) {
    val colors = LocalSoulbeetColors.current
    val word = LocalSoulbeetTypography.current.body.copy(fontSize = 15.sp, lineHeight = 20.sp)
    val playWord = word.copy(fontWeight = FontWeight.SemiBold)
    val shuffleWord = word.copy(fontWeight = FontWeight.Medium)
    val play = stringResource(R.string.android_common_play)
    val shuffle = stringResource(R.string.android_common_shuffle)
    val takesPress = rememberTakesPress()
    val measurer = rememberTextMeasurer()
    BoxWithConstraints(modifier.fillMaxWidth()) {
        @Composable
        fun width(word: String, style: TextStyle): Dp =
            with(LocalDensity.current) { measurer.measure(word, style).size.width.toDp() }
        val circles = (Height + Between) * listOfNotNull(offline, dots).size
        val playWidth = width(play, playWord)
        val pill = IconAndSpace + Sides * 2
        val fits = playWidth + pill + Between + width(shuffle, shuffleWord) + pill + circles <= maxWidth
        val playRoom = maxWidth - Between - Height - circles
        val playHasIcon = fits || playWidth + pill <= playRoom
        // The largest text on the smallest phone: the word gets smaller before it gets cut.
        val tight = !playHasIcon && playWidth + Sides * 2 > playRoom
        val playStyle = if (tight) {
            val share = ((playRoom - Sides - 1.dp) / playWidth).coerceAtMost(1f)
            with(LocalDensity.current) { playWord.copy(fontSize = (playWord.fontSize.toDp() * share).toSp()) }
        } else {
            playWord
        }
        Row(
            horizontalArrangement = Arrangement.spacedBy(Between),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .weight(1f, fill = false)
                    .alpha(if (enabled) 1f else 0.5f)
                    .clip(SoulbeetShapes.full)
                    .background(colors.leafSolid)
                    .clickable(enabled = enabled, role = Role.Button) { if (takesPress()) onPlay() },
            ) {
                PillWords(
                    Icons.Filled.PlayArrow.takeIf { playHasIcon }, play, playStyle.copy(color = colors.leafInk),
                    sides = if (tight) Sides / 2 else Sides,
                )
            }
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .quietCircle(enabled)
                    .clickable(enabled = enabled, role = Role.Button) { if (takesPress()) onShuffle() }
                    .then(if (fits) Modifier else Modifier.size(Height).semantics { contentDescription = shuffle }),
            ) {
                if (fits) {
                    PillWords(Icons.Filled.Shuffle, shuffle, shuffleWord.copy(color = colors.textPrimary))
                } else {
                    Icon(Icons.Filled.Shuffle, null, Modifier.size(20.dp), colors.textPrimary)
                }
            }
            offline?.invoke()
            dots?.invoke()
        }
    }
}

/**
 * After a Drop the songs move and their sheet gets shorter. The second tap of a double tap must not press
 * what came to its place, so only keys count until the lock opens: they stay with their button.
 */
@Composable
internal fun rememberTakesPress(): () -> Boolean {
    val decisions = LocalSongDecisions.current
    val input = LocalInputModeManager.current
    return remember(decisions, input) { { input.inputMode == InputMode.Keyboard || !decisions.isLocked } }
}

@Composable
private fun PillWords(icon: ImageVector?, word: String, style: TextStyle, sides: Dp = Sides) {
    Row(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.height(Height).padding(horizontal = sides),
    ) {
        if (icon != null) Icon(icon, contentDescription = null, tint = style.color, modifier = Modifier.size(18.dp))
        Text(word, style = style, maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis)
    }
}

/** Holds the room of [songs] rows while they load, so the sheet and its buttons stay where they are. */
fun Modifier.roomForSongs(songs: Int, between: Dp): Modifier =
    heightIn(min = (SongRow + between) * songs - between)

/** Kept music is complete only when each of its songs is on this phone, also those that came in later. */
internal fun offlineProgress(
    progress: PinDownloadProgress?,
    kept: Boolean,
    tracks: List<FfiTrack>,
    saved: Set<String>,
): PinDownloadProgress? {
    val here = tracks.count { it.id in saved }
    return when {
        progress?.phase == PinDownloadPhase.INCOMPLETE -> {
            // The worker counts only what is missing.
            val left = if (here < tracks.size) tracks.size - here else progress.total - progress.completed
            progress.copy(completed = here, total = here + left)
        }
        progress == null && kept && tracks.isNotEmpty() && here < tracks.size ->
            PinDownloadProgress(here, tracks.size, PinDownloadPhase.INCOMPLETE)
        else -> offlineProgress(progress, kept, tracks.size)
    }
}

/** For a row, which knows only how many [songs] there are. Nothing of nothing is not complete. */
internal fun offlineProgress(progress: PinDownloadProgress?, kept: Boolean, songs: Int): PinDownloadProgress? =
    progress ?: PinDownloadProgress(phase = PinDownloadPhase.QUEUED).takeIf { kept && songs == 0 }

/**
 * Gives up the whole copy, for a song that can never be downloaded. An open menu keeps its entries,
 * whatever comes in meanwhile.
 */
@Composable
fun OfflineRemovalEntry(progress: PinDownloadProgress?, always: Boolean = false, onRemove: () -> Unit) {
    val offered = remember { always || progress?.phase == PinDownloadPhase.INCOMPLETE }
    if (offered) MenuEntry(Icons.Outlined.CloudOff, stringResource(R.string.library_offline_remove), onRemove)
}

/** Keeps a collection on this phone. The circle has one size, whatever it says. */
@Composable
fun OfflineCircle(
    kept: Boolean,
    progress: PinDownloadProgress?,
    enabled: Boolean,
    onToggle: () -> Unit,
    /** Goes on where the download ended. */
    onRest: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val takesPress = rememberTakesPress()
    val incomplete = progress?.phase == PinDownloadPhase.INCOMPLETE
    // How many songs there are is known shortly after it starts.
    val loading = progress?.takeIf { it.phase == PinDownloadPhase.DOWNLOADING && it.total > 0 }
    val done = progress?.completed.toString()
    val total = progress?.total.toString()
    val label = when {
        incomplete -> stringResource(R.string.library_offline_incomplete, done, total)
        loading != null -> stringResource(R.string.library_offline_loading, done, total)
        progress != null -> stringResource(R.string.library_offline_waiting)
        kept -> stringResource(R.string.library_offline_remove)
        else -> stringResource(R.string.library_offline_keep)
    }
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .size(Height)
            .quietCircle(enabled)
            .clickable(enabled = enabled, role = Role.Button) {
                if (takesPress()) {
                    if (incomplete) onRest() else onToggle()
                }
            }
            .semantics { contentDescription = label },
    ) {
        if (loading != null) {
            CircularProgressIndicator(
                progress = { loading.fraction ?: 0f },
                modifier = Modifier.size(20.dp),
                strokeWidth = 2.dp,
                color = colors.leafText,
                trackColor = colors.surfaceHighest,
            )
        } else {
            val (icon, tint) = when {
                incomplete -> Icons.Outlined.WarningAmber to colors.gold
                progress != null -> Icons.Outlined.Schedule to colors.textSecondary
                kept -> Icons.Outlined.CloudDone to colors.leafText
                else -> Icons.Outlined.FileDownload to colors.textSecondary
            }
            Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(20.dp))
        }
    }
}
