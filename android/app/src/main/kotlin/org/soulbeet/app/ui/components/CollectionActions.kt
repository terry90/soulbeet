package org.soulbeet.app.ui.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.outlined.CloudDone
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.FileDownload
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.PinDownloadProgress
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.PinDownloadPhase

private val Between = 8.dp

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
    val shuffleWord = pillWord.copy(fontWeight = FontWeight.Medium)
    val play = stringResource(R.string.android_common_play)
    val shuffle = stringResource(R.string.android_common_shuffle)
    val takesPress = rememberTakesPress()
    val playWidth = wordWidth(play, playWord)
    val shuffleWidth = wordWidth(shuffle, shuffleWord)
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val circles = (PlayPillHeight + Between) * listOfNotNull(offline, dots).size
        val pill = PlayPillIcon + PlayPillSides * 2
        val fits = playWidth + pill + Between + shuffleWidth + pill + circles <= maxWidth
        val playRoom = maxWidth - Between - PlayPillHeight - circles
        val playHasIcon = fits || playWidth + pill <= playRoom
        // The word goes before it gets cut: first the room at its sides, then the word itself.
        val tight = !playHasIcon && playWidth + PlayPillSides * 2 > playRoom
        val worded = playHasIcon || playWidth + PlayPillSides <= playRoom
        Row(
            horizontalArrangement = Arrangement.spacedBy(Between),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PlayPill(
                word = play,
                onClick = { if (takesPress()) onPlay() },
                enabled = enabled,
                hasWord = worded,
                hasSign = playHasIcon,
                sides = if (tight) PlayPillSides / 2 else PlayPillSides,
                modifier = Modifier.weight(1f, fill = false),
            )
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .quietCircle(enabled)
                    .clickable(enabled = enabled, role = Role.Button) { if (takesPress()) onShuffle() }
                    .then(if (fits) Modifier else Modifier.size(PlayPillHeight).semantics { contentDescription = shuffle }),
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
            .size(PlayPillHeight)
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
