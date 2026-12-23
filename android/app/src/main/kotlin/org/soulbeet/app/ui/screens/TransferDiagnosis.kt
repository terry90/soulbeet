package org.soulbeet.app.ui.screens

import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.data.refusalText
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.core.FfiDiagnosis
import org.soulbeet.core.FfiDiagnosisAttempt
import org.soulbeet.core.FfiDiagnosisEvent
import org.soulbeet.core.FfiDiagnosisFailure
import org.soulbeet.core.FfiDiagnosisSearch
import org.soulbeet.core.FfiDiagnosisStage
import org.soulbeet.core.FfiRetryAdvice

/** What the server recorded about a download, null while it is asked. [said] stands above it already. */
@Composable
internal fun TransferDiagnosis(answer: Result<FfiDiagnosis>?, said: List<String>) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val diagnosis = answer?.getOrNull()
    val refused = answer?.exceptionOrNull()
    Column(
        modifier = Modifier.padding(top = 10.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        when {
            refused != null -> Text(
                text = stringResource(refusalText(refused)),
                style = type.bodySm,
                color = colors.crimsonText,
                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            )
            diagnosis == null -> Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            ) {
                CircularProgressIndicator(Modifier.size(14.dp), color = colors.leafSolid, strokeWidth = 2.dp)
                Text(stringResource(R.string.downloads_diag_loading), style = type.bodySm, color = colors.textSecondary)
            }
            else -> {
                diagnosis.failure?.let { Failure(it, said) }
                if (diagnosis.attempts.isNotEmpty()) Attempts(diagnosis.attempts)
                diagnosis.search?.let { Search(it) }
                if (diagnosis.timeline.isNotEmpty()) Timeline(diagnosis.timeline)
                if (diagnosis == nothingRecorded) {
                    Text(stringResource(R.string.downloads_diag_empty), style = type.bodySm, color = colors.textSecondary)
                }
            }
        }
    }
}

private val nothingRecorded = FfiDiagnosis(failure = null, attempts = emptyList(), search = null, timeline = emptyList())

@Composable
private fun Failure(failure: FfiDiagnosisFailure, said: List<String>) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Card(colors.crimsonSurface, colors.crimsonText.copy(alpha = 0.25f)) {
        Text(
            text = "${stringResource(stageText(failure.stage))} · ${stringResource(adviceText(failure.advice))}",
            style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
            color = colors.crimsonText,
        )
        Text(failure.code, style = type.monoSm, color = colors.textSecondary)
        if (failure.said.isNotBlank() && failure.said !in said) {
            Text(failure.said, style = type.bodySm, color = colors.crimsonText)
        }
        failure.action?.let {
            Text(
                text = stringResource(R.string.downloads_diag_action, it, failure.actionPlace.orEmpty()),
                style = type.bodySm,
                color = colors.gold,
            )
        }
    }
}

@Composable
private fun Attempts(attempts: List<FfiDiagnosisAttempt>) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Part(stringResource(R.string.downloads_diag_tried_sources, attempts.size)) {
        attempts.forEach { attempt ->
            Card(colors.sunken, colors.borderSubtle) {
                val source = attempt.source ?: stringResource(R.string.downloads_diag_unknown_source)
                Text(
                    text = listOfNotNull("#${attempt.attempt} $source", attempt.service).joinToString(" · "),
                    style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                    color = colors.textPrimary,
                )
                val outcome = outcomeText(attempt.outcome)?.let { stringResource(it) } ?: attempt.outcome
                Text(
                    text = listOfNotNull(outcome, attempt.seconds?.let(::span)).joinToString(" · "),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
                attempt.said?.let { Text(it, style = type.bodySm, color = colors.crimsonText) }
            }
        }
    }
}

@Composable
private fun Search(search: FfiDiagnosisSearch) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Part(stringResource(R.string.downloads_diag_search_heading)) {
        val counts = listOf(
            R.string.downloads_diag_locked to search.locked,
            R.string.downloads_diag_below_floor to search.belowFloor,
            R.string.downloads_diag_non_audio to search.notAudio,
        ).filter { (_, count) -> count > 0u }.map { (text, count) -> stringResource(text, count.toInt()) }
        val found = listOf(foundText(search.responses.toInt(), search.files.toInt())) + counts
        Text(found.joinToString(" · "), style = type.bodySm, color = colors.textPrimary)
        if (search.query.isNotEmpty()) {
            Text(
                text = stringResource(R.string.downloads_diag_query, search.query),
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }
        search.rejected.forEach {
            Text("${reasonText(it.reason)}: ${it.count}", style = type.bodySm, color = colors.textSecondary)
        }
        if (search.closest.isNotEmpty()) {
            Text(
                text = stringResource(R.string.downloads_diag_closest_skipped),
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }
        search.closest.forEach {
            Card(colors.sunken, colors.borderSubtle) {
                Text(it.name, style = type.bodySm.copy(fontWeight = FontWeight.Medium), color = colors.textPrimary)
                Text("${reasonText(it.reason)} · ${it.source}", style = type.bodySm, color = colors.textSecondary)
            }
        }
    }
}

@Composable
private fun Timeline(events: List<FfiDiagnosisEvent>) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var isOpen by rememberSaveable { mutableStateOf(false) }
    Column {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            modifier = Modifier.fillMaxWidth().opensBelow(isOpen) { isOpen = it }.heightIn(min = 48.dp),
        ) {
            Text(
                text = stringResource(R.string.downloads_diag_stage_timeline, events.size),
                style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                color = colors.textSecondary,
            )
            Icon(
                imageVector = if (isOpen) Icons.Filled.KeyboardArrowUp else Icons.Filled.KeyboardArrowDown,
                contentDescription = null,
                tint = colors.textSecondary,
                modifier = Modifier.size(16.dp),
            )
        }
        if (isOpen) {
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                events.forEach { event ->
                    val responses = event.responses
                    val found = responses?.let { foundText(it.toInt(), event.files?.toInt() ?: 0) }
                    val stage = event.stage?.let { stringResource(stageText(it)) }
                    val line = listOfNotNull(stage, event.event) + event.told + listOfNotNull(found)
                    Text(line.joinToString(" · "), style = type.bodySm, color = colors.textSecondary)
                }
            }
        }
    }
}

@Composable
private fun Part(title: String, content: @Composable ColumnScope.() -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = title,
            style = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.SemiBold),
            color = LocalSoulbeetColors.current.textSecondary,
            modifier = Modifier.semantics { heading() },
        )
        content()
    }
}

@Composable
private fun Card(color: Color, border: Color, content: @Composable ColumnScope.() -> Unit) {
    Surface(
        color = color,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, border),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp), content = content)
    }
}

@Composable
private fun foundText(responses: Int, files: Int): String = listOf(
    pluralStringResource(R.plurals.downloads_diag_responses, responses, responses),
    pluralStringResource(R.plurals.downloads_diag_files, files, files),
).joinToString(", ")

private fun span(seconds: ULong): String =
    if (seconds < 60u) "${seconds}s" else "${seconds / 60u}m ${(seconds % 60u).toString().padStart(2, '0')}s"

@Composable
private fun reasonText(reason: String): String = when (reason) {
    "version_veto" -> R.string.downloads_diag_reason_version
    "duration_delta" -> R.string.downloads_diag_reason_duration
    "artist_gate" -> R.string.downloads_diag_reason_artist
    "title_mismatch" -> R.string.downloads_diag_reason_title
    "below_threshold" -> R.string.downloads_diag_reason_not_close
    "format_filtered" -> R.string.downloads_diag_reason_format
    "bitrate_filtered" -> R.string.downloads_diag_reason_bitrate
    "queue_length" -> R.string.downloads_diag_reason_queue
    "locked_only" -> R.string.downloads_diag_reason_locked
    "excluded_source" -> R.string.downloads_diag_reason_excluded
    else -> null
}?.let { stringResource(it) } ?: reason

@StringRes
private fun outcomeText(outcome: String): Int? = when (outcome) {
    "imported" -> R.string.downloads_state_in_library
    "downloaded" -> R.string.downloads_state_downloaded
    "completed" -> R.string.downloads_state_completed
    "failed", "dead_lettered" -> R.string.downloads_state_failed
    "skipped" -> R.string.downloads_state_needs_match
    "downloading" -> R.string.downloads_state_downloading
    "importing" -> R.string.downloads_state_organizing
    "in_progress" -> R.string.downloads_state_in_progress
    "cancelled" -> R.string.downloads_state_cancelled
    else -> null
}

@StringRes
private fun stageText(stage: FfiDiagnosisStage): Int = when (stage) {
    FfiDiagnosisStage.INPUT -> R.string.downloads_diag_stage_request
    FfiDiagnosisStage.LIBRARY_CHECK -> R.string.downloads_diag_stage_library
    FfiDiagnosisStage.METADATA -> R.string.downloads_diag_stage_metadata
    FfiDiagnosisStage.SOURCE_SEARCH -> R.string.downloads_diag_stage_search
    FfiDiagnosisStage.ENQUEUE -> R.string.downloads_diag_stage_queueing
    FfiDiagnosisStage.TRANSFER -> R.string.downloads_diag_stage_download
    FfiDiagnosisStage.FILE_LOOKUP -> R.string.downloads_diag_stage_locating
    FfiDiagnosisStage.VERIFY -> R.string.downloads_diag_stage_verifying
    FfiDiagnosisStage.IMPORT -> R.string.downloads_diag_stage_organizing
    FfiDiagnosisStage.INDEX -> R.string.downloads_diag_stage_scan
    FfiDiagnosisStage.DELETE -> R.string.downloads_diag_stage_delete
    FfiDiagnosisStage.PLAYLIST -> R.string.downloads_diag_stage_playlist
    FfiDiagnosisStage.SHARE -> R.string.downloads_diag_stage_share
    FfiDiagnosisStage.RETAG -> R.string.downloads_diag_stage_tags
}

@StringRes
private fun adviceText(advice: FfiRetryAdvice): Int = when (advice) {
    FfiRetryAdvice.SAME_SOURCE_LATER -> R.string.downloads_diag_advice_later
    FfiRetryAdvice.OTHER_SOURCE -> R.string.downloads_diag_advice_source
    FfiRetryAdvice.OTHER_QUERY -> R.string.downloads_diag_advice_query
    FfiRetryAdvice.NEEDS_DECISION -> R.string.downloads_diag_advice_manual
    FfiRetryAdvice.NEEDS_USER -> R.string.downloads_diag_advice_config
    FfiRetryAdvice.NOT_RETRYABLE -> R.string.downloads_diag_advice_no_retry
    FfiRetryAdvice.PER_ITEM -> R.string.downloads_diag_advice_items
}
