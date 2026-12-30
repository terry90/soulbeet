package org.soulbeet.app.ui.screens

import org.soulbeet.app.ui.components.BesideOrUnder
import android.text.format.DateFormat
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Date
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils.formatBytes
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.core.FfiDiagnosis
import org.soulbeet.core.FfiNotListed
import org.soulbeet.core.FfiSongResult
import org.soulbeet.core.FfiTransferDetails
import org.soulbeet.core.FfiTransferResult

/** The technical side of a download, which the list itself leaves out. What is not known is left out here. */
@Composable
internal fun TransferDetailsDialog(
    title: String,
    details: FfiTransferDetails,
    lossyService: String?,
    onDiagnose: suspend (jobId: String) -> Result<FfiDiagnosis>,
    onClose: () -> Unit,
) {
    val bytes = { bytes: Long -> listOf(formatBytes(bytes)).takeIf { bytes > 0 }.orEmpty() }
    val lines = listOf(
        R.string.downloads_label_result to details.results.flatMap { resultLines(it, alone = details.results.size == 1) },
        R.string.downloads_label_last_check to listOfNotNull(details.lastCheck?.let { dayAndTime(it) }),
        R.string.downloads_label_next_try to listOfNotNull(details.triesAgainAt?.let { dayAndTime(it) }),
        R.string.downloads_label_service to listOfNotNull(details.service),
        R.string.downloads_label_source to listOf(details.sources.joinToString()).filter { it.isNotEmpty() },
        R.string.downloads_label_size to bytes(details.sizeBytes.toLong()),
        R.string.downloads_label_speed to bytes(details.speedBps.toLong()).map { "$it/s" },
        R.string.downloads_label_file to listOfNotNull(details.file),
        R.string.downloads_label_kept_in to listOfNotNull(details.keptIn),
    )
    DetailsDialog(
        title = title,
        facts = lines,
        output = details.output,
        onClose = onClose,
        lossyService = lossyService?.takeIf { it == details.service },
    ) {
        details.jobId?.let { jobId ->
            val diagnosis by produceState<Result<FfiDiagnosis>?>(null, jobId) { value = onDiagnose(jobId) }
            val said = details.results.mapNotNull { (it.result as? FfiSongResult.Problem)?.said }
            TransferDiagnosis(diagnosis, said)
        }
    }
}

/** [facts] under their labels, then what the importer printed. A label without one is left out. */
@Composable
internal fun DetailsDialog(
    title: String,
    facts: List<Pair<Int, List<String>>>,
    output: String?,
    onClose: () -> Unit,
    lossyService: String? = null,
    below: @Composable () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val lines = facts.filter { (_, values) -> values.isNotEmpty() }

    AlertDialog(
        onDismissRequest = onClose,
        containerColor = colors.surfaceHigh,
        title = {
            Text(
                text = stringResource(R.string.downloads_details_for, title),
                style = type.titleMd,
                color = colors.textPrimary,
            )
        },
        text = {
            BoxWithConstraints(Modifier.verticalScroll(rememberScrollState())) {
                val measurer = rememberTextMeasurer()
                val widest = lines.maxOfOrNull { (label, _) ->
                    measurer.measure(stringResource(label), type.bodySm, softWrap = false).size.width
                } ?: 0
                val labels = with(LocalDensity.current) { widest.toDp() }.coerceAtMost(maxWidth * 2 / 5)
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    lines.forEach { (label, values) ->
                        BesideOrUnder(
                            labelWidth = labels,
                            label = {
                                Text(text = stringResource(label), style = type.bodySm, color = colors.textSecondary)
                            },
                            value = {
                                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    values.forEach {
                                        Text(
                                            text = it,
                                            style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                            color = colors.textPrimary,
                                        )
                                    }
                                    if (label == R.string.downloads_label_service) {
                                        lossyService?.let { LossyMark(it) }
                                    }
                                }
                            },
                        )
                    }
                    if (output != null) {
                        Column(
                            modifier = Modifier.padding(top = 10.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Text(
                                text = stringResource(R.string.downloads_importer_output),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                            Surface(
                                color = colors.sunken,
                                shape = SoulbeetShapes.sm,
                                border = BorderStroke(1.dp, colors.borderSubtle),
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text(
                                    text = output,
                                    style = type.monoSm.copy(fontSize = 11.sp, lineHeight = 16.sp),
                                    color = colors.textSecondary,
                                    modifier = Modifier
                                        .heightIn(max = 192.dp)
                                        .verticalScroll(rememberScrollState())
                                        .padding(12.dp),
                                )
                            }
                        }
                    }
                    below()
                }
            }
        },
        confirmButton = {
            CloseButton(stringResource(R.string.android_common_close), onClose, Modifier.fillMaxWidth())
        },
    )
}

/** [seconds] since 1970, as the clock of this device says it. */
@Composable
internal fun clockTime(seconds: Long): String =
    DateFormat.getTimeFormat(LocalContext.current).format(Date(seconds * 1000))

/** The same with the day. */
@Composable
private fun dayAndTime(seconds: Long): String {
    val at = Instant.ofEpochSecond(seconds).atZone(ZoneId.systemDefault())
    val time = clockTime(seconds)
    if (at.toLocalDate() == LocalDate.now(at.zone)) return stringResource(R.string.downloads_last_check_today, time)
    val calendar = DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM)
        .withLocale(LocalConfiguration.current.locales[0])
    return "${at.format(calendar)}, $time"
}

/** In plain words, then in those of the server, under the names of its songs when an album has more than one. */
@Composable
private fun resultLines(of: FfiTransferResult, alone: Boolean): List<String> {
    val result = of.result
    val plain = stringResource(
        when (result) {
            is FfiSongResult.Problem -> problemText(result.problem)
            is FfiSongResult.NotListed -> when (result.why) {
                FfiNotListed.NOT_THERE -> R.string.errors_code_index_not_found_after_scan
                FfiNotListed.NO_SCAN -> R.string.errors_code_index_no_scan_possible
                FfiNotListed.SCAN_FAILED -> R.string.errors_code_scan_failed
                FfiNotListed.UNREACHABLE -> R.string.errors_code_navidrome_unreachable
                FfiNotListed.PAUSED -> R.string.errors_code_navidrome_circuit_open
                FfiNotListed.SIGN_IN -> R.string.errors_code_navidrome_auth_failed
                FfiNotListed.NOT_LINKED -> R.string.errors_code_navidrome_not_linked
                FfiNotListed.REFUSED -> R.string.errors_code_navidrome_refused
            }
            FfiSongResult.WaitingForScan -> R.string.downloads_result_waiting_scan
            FfiSongResult.InLibrary -> R.string.downloads_state_in_library
            FfiSongResult.Imported -> R.string.downloads_state_imported
            FfiSongResult.Cancelled -> R.string.downloads_state_cancelled
        },
    )
    val said = (result as? FfiSongResult.Problem)?.said?.trim().orEmpty()
    return listOf(if (alone) plain else "${of.songs.joinToString()}: $plain", said).filter { it.isNotEmpty() }
}
