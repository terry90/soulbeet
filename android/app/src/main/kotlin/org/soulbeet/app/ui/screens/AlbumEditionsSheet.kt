package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AlbumEditionsUi
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.AlbumEditionUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.ListMessage
import org.soulbeet.app.ui.components.SheetList
import org.soulbeet.app.ui.editionLine

/** The audio editions of an album in the library. A picked one opens with its own songs. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AlbumEditionsSheet(
    album: AlbumEditionsUi,
    onDismiss: () -> Unit,
    onPick: (AlbumEditionUi) -> Unit,
    onRetry: () -> Unit,
    notice: UiNotice? = null,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        SheetList(rowSpacing = 8.dp, contentKey = album.albumId) {
            item {
                Column(
                    modifier = Modifier.padding(bottom = 4.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(
                        text = stringResource(R.string.search_editions_btn),
                        style = type.titleMd,
                        color = colors.textPrimary,
                        modifier = Modifier.semantics { heading() },
                    )
                    Text(
                        text = listOf(album.title, album.artist).filter(String::isNotBlank).joinToString(" · "),
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            item {
                val editions = album.editions.orEmpty()
                Box {
                    // Its room stays under a short list, so the sheet does not shrink.
                    EditionsMessage(
                        album,
                        onRetry,
                        if (editions.isEmpty()) Modifier else Modifier.alpha(0f).clearAndSetSemantics {},
                    )
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        for (edition in editions) EditionRow(edition, editions, onPick)
                    }
                }
            }
        }
    }
}

@Composable
private fun EditionsMessage(album: AlbumEditionsUi, onRetry: () -> Unit, modifier: Modifier) {
    val loading = album.editions == null
    val failure = stringResource(R.string.android_library_editions_failed)
    ListMessage(
        icon = if (album.failed) Icons.Outlined.WarningAmber else Icons.Outlined.Album,
        title = when {
            album.failed -> failure
            loading -> stringResource(R.string.search_loading_editions)
            else -> stringResource(R.string.search_no_editions_title)
        },
        action = if (album.failed) stringResource(R.string.android_common_retry) else null,
        onAction = onRetry,
        busy = loading,
        failed = album.failed,
        modifier = modifier,
        roomFor = failure,
    )
}

@Composable
private fun EditionRow(edition: AlbumEditionUi, all: List<AlbumEditionUi>, onPick: (AlbumEditionUi) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val songs = pluralStringResource(R.plurals.android_plural_tracks, edition.trackCount, edition.trackCount)
    Surface(
        onClick = { onPick(edition) },
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp),
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(edition.title, style = type.body, color = colors.textPrimary)
            edition.disambiguation?.let { Text(it, style = type.bodySm, color = colors.accentText) }
            Text(
                text = editionLine(edition, all, songs),
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }
    }
}
