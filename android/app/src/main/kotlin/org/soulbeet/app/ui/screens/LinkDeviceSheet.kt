package org.soulbeet.app.ui.screens

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.PersistableBundle
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.filled.WarningAmber
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.WriterException
import com.google.zxing.common.BitMatrix
import com.google.zxing.qrcode.QRCodeWriter
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import kotlinx.coroutines.delay
import org.soulbeet.app.R
import org.soulbeet.app.data.DevicePairingController.Companion.formatManualCode
import org.soulbeet.app.data.LinkDeviceState
import org.soulbeet.app.data.LinkDeviceView
import org.soulbeet.app.data.LinkPhase
import org.soulbeet.app.data.PairingCode
import org.soulbeet.app.data.PairingFailure
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.SheetContent
import java.util.Locale

private enum class CopyState { IDLE, COPIED, FAILED }

private const val COPIED_MS = 2_000L

/** How long a code lasts, for the words of a sheet that has not had one yet. */
private const val USUAL_SECS = 90L
private const val LAST_SECS = 30L

/** Longer words leave no room for the code on the narrowest phones. */
private const val LONG_COPY_CHARS = 9

// Light around dark squares, whatever the theme, so that cameras find them at once.
private val QrPaper = Color(0xFFF6F2FB)
private val QrInk = Color(0xFF0F0518)

/**
 * Link a Device in every state. All of them lie in the same places, so neither the sheet nor its
 * two buttons move when a code arrives, ends or links a device.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LinkDeviceSheet(
    state: LinkDeviceState,
    onClose: () -> Unit,
    onAgain: () -> Unit,
    onDone: () -> Unit,
    onCheck: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val view = state.view
    val context = LocalContext.current
    val title = stringResource(R.string.settings_link_device_title)
    var copy by remember(view.code) { mutableStateOf(CopyState.IDLE) }
    LaunchedEffect(view.code, copy) {
        if (copy == CopyState.COPIED) {
            delay(COPIED_MS)
            copy = CopyState.IDLE
        }
    }
    val squares = remember(view.code) { view.code?.let { qrSquares(it.qrUri) } }
    val ended = when (view.phase) {
        LinkPhase.Creating, LinkPhase.Live, LinkPhase.Checking -> false
        else -> true
    }

    ModalBottomSheet(
        onDismissRequest = onClose,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        SheetContent(Modifier.semantics { paneTitle = title }) {
            Announcement(spoken(view, copy))
            Header(view, state.username, typeOnly = view.code != null && squares == null, onClose)
            Box(Modifier.fillMaxWidth().weight(1f, fill = false)) {
                CodeLayout(
                    state = state,
                    squares = squares,
                    copy = copy,
                    onCopy = { copy = if (copyCode(context, title, it)) CopyState.COPIED else CopyState.FAILED },
                    onCheck = onCheck,
                    modifier = Modifier
                        .then(if (ended) Modifier.gone() else Modifier)
                        .verticalScroll(rememberScrollState(), enabled = !ended)
                        .padding(horizontal = 20.dp, vertical = 16.dp),
                )
                if (ended) Outcome(view.phase, Modifier.matchParentSize().padding(horizontal = 20.dp))
            }
            HorizontalDivider(color = colors.borderSubtle)
            Actions(view, onClose, onAgain, onDone)
        }
    }
}

/** Keeps the size of what nobody sees or reads now. */
private fun Modifier.gone(): Modifier = alpha(0f).clearAndSetSemantics {}

/** What a screen reader says by itself, once each. */
@Composable
private fun Announcement(words: String) {
    Spacer(
        Modifier.size(1.dp).semantics {
            liveRegion = LiveRegionMode.Polite
            if (words.isNotEmpty()) contentDescription = words
        },
    )
}

@Composable
private fun spoken(view: LinkDeviceView, copy: CopyState): String = when (val phase = view.phase) {
    LinkPhase.Creating -> stringResource(R.string.settings_link_device_generating)
    LinkPhase.Live, LinkPhase.Checking -> when {
        copy == CopyState.COPIED -> stringResource(R.string.settings_common_copied)
        copy == CopyState.FAILED -> stringResource(R.string.settings_link_device_copy_failed)
        view.unchecked -> stringResource(R.string.settings_link_device_check_failed)
        phase == LinkPhase.Live && view.leftSecs <= LAST_SECS ->
            stringResource(R.string.settings_link_device_expires_soon)
        else -> ""
    }
    is LinkPhase.Linked -> linkedTo(phase.device)
    LinkPhase.Expired -> stringResource(R.string.settings_link_device_expired_title)
    LinkPhase.Cancelled -> stringResource(R.string.settings_link_device_revoked_title)
    is LinkPhase.Failed -> {
        val title = stringResource(R.string.settings_link_device_failed_title)
        // Without the time, which would be read again every second.
        if (view.leftSecs > 0) title else "$title ${failureText(phase.failure, 0)}"
    }
}

@Composable
private fun linkedTo(device: String?): String = if (device.isNullOrBlank()) {
    stringResource(R.string.settings_link_device_connected_generic)
} else {
    stringResource(R.string.settings_link_device_connected_to, device.trim())
}

@Composable
private fun failureText(failure: PairingFailure, leftSecs: Long): String = when (failure) {
    is PairingFailure.TooMany -> if (leftSecs > 0) {
        val time = String.format(Locale.ROOT, "%d:%02d", leftSecs / 60, leftSecs % 60)
        stringResource(R.string.settings_link_device_too_many_wait, time)
    } else {
        stringResource(R.string.settings_link_device_too_many)
    }
    PairingFailure.ChoosePassword -> stringResource(R.string.settings_link_device_choose_password)
    PairingFailure.SignedOut -> stringResource(R.string.errors_session_expired)
    PairingFailure.Unreachable -> stringResource(R.string.errors_server_unreachable)
    PairingFailure.Gone, PairingFailure.Other -> stringResource(R.string.errors_try_again)
}

private data class Head(@StringRes val title: Int, val text: String)

@Composable
private fun headOf(phase: LinkPhase, username: String, lastsSecs: Long, leftSecs: Long, typeOnly: Boolean): Head =
    when (phase) {
        LinkPhase.Creating, LinkPhase.Live, LinkPhase.Checking -> Head(
            R.string.settings_link_device_title,
            stringResource(
                if (typeOnly) {
                    R.string.settings_link_device_modal_subtitle_type
                } else {
                    R.string.settings_link_device_modal_subtitle
                },
                username,
            ),
        )
        is LinkPhase.Linked -> Head(
            R.string.settings_link_device_linked_title,
            stringResource(R.string.settings_link_device_linked_desc, username),
        )
        LinkPhase.Expired -> {
            val lasts = (if (lastsSecs > 0) lastsSecs else USUAL_SECS).toInt()
            Head(
                R.string.settings_link_device_expired_title,
                pluralStringResource(R.plurals.settings_link_device_expired_desc, lasts, lasts, username),
            )
        }
        LinkPhase.Cancelled -> Head(
            R.string.settings_link_device_revoked_title,
            stringResource(R.string.settings_link_device_revoked_desc, username),
        )
        is LinkPhase.Failed -> Head(R.string.settings_link_device_failed_title, failureText(phase.failure, leftSecs))
    }

/** What the top can say besides, which gives it its height. */
private val OtherPhases = listOf(
    LinkPhase.Live,
    LinkPhase.Linked(null),
    LinkPhase.Expired,
    LinkPhase.Cancelled,
    LinkPhase.Failed(PairingFailure.TooMany(USUAL_SECS)),
    LinkPhase.Failed(PairingFailure.ChoosePassword),
    LinkPhase.Failed(PairingFailure.SignedOut),
    LinkPhase.Failed(PairingFailure.Unreachable),
    LinkPhase.Failed(PairingFailure.Other),
)

@Composable
private fun Header(view: LinkDeviceView, username: String, typeOnly: Boolean, onClose: () -> Unit) {
    val shown = headOf(view.phase, username, view.lastsSecs, view.leftSecs, typeOnly)
    Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp)) {
        Box(Modifier.weight(1f)) {
            OtherPhases.forEach { phase ->
                val other = headOf(phase, username, view.lastsSecs, USUAL_SECS, typeOnly = false)
                if (other != shown) HeadLines(other, Modifier.gone())
            }
            HeadLines(shown)
        }
        // The cross, not its target, ends on the line of the code, level with the title.
        IconButton(onClick = onClose, modifier = Modifier.offset(x = 17.dp, y = (-13).dp).size(48.dp)) {
            Icon(
                Icons.Filled.Close,
                stringResource(R.string.android_common_close),
                Modifier.size(18.dp),
                tint = LocalSoulbeetColors.current.textSecondary,
            )
        }
    }
}

@Composable
private fun HeadLines(head: Head, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            stringResource(head.title),
            Modifier.semantics { heading() },
            style = type.titleMd,
            color = colors.textPrimary,
        )
        Text(
            withStrong(head.text, SpanStyle(color = colors.textPrimary, fontWeight = FontWeight.SemiBold)),
            style = type.bodySm,
            color = colors.textSecondary,
        )
    }
}

/** The translations mark what stands out with `<strong>`, on the web too. */
internal fun withStrong(text: String, strong: SpanStyle): AnnotatedString = buildAnnotatedString {
    text.split("<strong>").forEachIndexed { index, part ->
        if (index == 0) {
            append(part)
        } else {
            withStyle(strong) { append(part.substringBefore("</strong>")) }
            append(part.substringAfter("</strong>", ""))
        }
    }
}

/** What became of the code, in the middle of the room it left. */
@Composable
private fun Outcome(phase: LinkPhase, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val (icon, tint, circle) = when (phase) {
        is LinkPhase.Linked -> Triple(Icons.Filled.Check, colors.leafText, colors.leafSurface)
        LinkPhase.Expired -> Triple(Icons.Filled.Schedule, colors.textSecondary, colors.surfaceHigh)
        is LinkPhase.Failed -> Triple(Icons.Filled.WarningAmber, colors.gold, colors.goldSurface)
        else -> Triple(Icons.Filled.Close, colors.textSecondary, colors.surfaceHigh)
    }
    Column(
        modifier.testTag("link-device-outcome"),
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            Modifier.size(56.dp).background(circle, SoulbeetShapes.full)
                .border(1.dp, tint.copy(alpha = 0.35f), SoulbeetShapes.full),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = null, Modifier.size(26.dp), tint = tint)
        }
        if (phase is LinkPhase.Linked) {
            Text(
                linkedTo(phase.device),
                style = LocalSoulbeetTypography.current.body.copy(fontSize = 16.sp, fontWeight = FontWeight.SemiBold),
                color = colors.textPrimary,
                textAlign = TextAlign.Center,
            )
        }
    }
}

/** The code and everything about it. While there is none, only its places are. */
@Composable
private fun CodeLayout(
    state: LinkDeviceState,
    squares: BitMatrix?,
    copy: CopyState,
    onCopy: (String) -> Unit,
    onCheck: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        // Before the code, so that no phone is too small to show it.
        if (state.isOpenHttp) {
            Row(
                Modifier.fillMaxWidth().background(colors.goldSurface, SoulbeetShapes.sm)
                    .border(1.dp, colors.gold.copy(alpha = 0.35f), SoulbeetShapes.sm)
                    .padding(12.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(Icons.Filled.WarningAmber, contentDescription = null, Modifier.size(18.dp), tint = colors.gold)
                Text(stringResource(R.string.settings_link_device_http_warning), style = type.bodySm, color = colors.gold)
            }
        }
        QrTile(state.view, squares, Modifier.align(Alignment.CenterHorizontally))
        Countdown(state.view, onCheck)
        CodeBox(state.view.code, copy, onCopy)
        Text(
            buildAnnotatedString {
                append(stringResource(R.string.settings_link_device_server_label))
                append(' ')
                withStyle(SpanStyle(color = colors.textSecondary, fontFamily = type.monoSm.fontFamily)) {
                    append(state.address)
                }
            },
            style = type.bodySm,
            color = colors.textMuted,
        )
    }
}

@Composable
private fun QrTile(view: LinkDeviceView, squares: BitMatrix?, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val alt = stringResource(R.string.settings_link_device_qr_alt)
    val paper = if (view.code != null) QrPaper else colors.sunken
    Box(
        modifier.size(208.dp).background(paper, RoundedCornerShape(14.dp)),
        contentAlignment = Alignment.Center,
    ) {
        when {
            squares != null -> Canvas(
                Modifier.size(180.dp).semantics {
                    role = Role.Image
                    contentDescription = alt
                },
            ) {
                // Whole pixels, so that no line shows between two squares.
                val side = (size.minDimension / squares.width).toInt().coerceAtLeast(1)
                val start = ((size.minDimension - side * squares.width) / 2).toInt()
                for (y in 0 until squares.height) {
                    for (x in 0 until squares.width) {
                        if (squares[x, y]) {
                            drawRect(
                                QrInk,
                                Offset((start + x * side).toFloat(), (start + y * side).toFloat()),
                                Size(side.toFloat(), side.toFloat()),
                            )
                        }
                    }
                }
            }
            view.code != null -> Text(
                stringResource(R.string.settings_link_device_qr_fallback),
                Modifier.padding(16.dp),
                style = LocalSoulbeetTypography.current.bodySm,
                color = QrInk,
                textAlign = TextAlign.Center,
            )
            view.phase == LinkPhase.Creating || view.phase == LinkPhase.Checking ->
                CircularProgressIndicator(Modifier.size(20.dp), color = colors.leafText, strokeWidth = 2.dp)
        }
    }
}

/** The squares of a pairing link, or null when there is nothing a camera could read. */
internal fun qrSquares(uri: String): BitMatrix? = try {
    val hints = mapOf(EncodeHintType.MARGIN to 0, EncodeHintType.ERROR_CORRECTION to ErrorCorrectionLevel.M)
    if (uri.isBlank()) null else QRCodeWriter().encode(uri, BarcodeFormat.QR_CODE, 0, 0, hints)
} catch (_: WriterException) {
    null
}

@Composable
private fun Countdown(view: LinkDeviceView, onCheck: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val runs = view.phase == LinkPhase.Live
    val color = if (view.leftSecs > LAST_SECS) colors.leafText else colors.gold
    val waiting = stringResource(R.string.settings_link_device_waiting)
    val failed = stringResource(R.string.settings_link_device_check_failed)
    val track = colors.borderDefault
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Canvas(Modifier.size(40.dp)) {
            val stroke = Stroke(3.2.dp.toPx(), cap = StrokeCap.Round)
            val edge = 4.dp.toPx()
            val area = Size(size.width - 2 * edge, size.height - 2 * edge)
            drawArc(track, 0f, 360f, false, Offset(edge, edge), area, style = stroke)
            if (runs) {
                val left = view.leftSecs.toFloat() / view.lastsSecs.coerceAtLeast(1)
                drawArc(color, -90f, 360f * left.coerceIn(0f, 1f), false, Offset(edge, edge), area, style = stroke)
            }
        }
        Column(Modifier.weight(1f)) {
            val time = String.format(Locale.ROOT, "%02d:%02d", view.leftSecs / 60, view.leftSecs % 60)
            Text(
                if (runs) stringResource(R.string.settings_link_device_countdown_remaining, time) else "",
                style = type.monoSm.copy(
                    fontSize = 14.sp,
                    lineHeight = 20.sp,
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = 0.em,
                ),
                color = color,
            )
            ChangingWords(
                words = listOf(waiting, failed),
                showing = when {
                    view.unchecked -> failed
                    runs -> waiting
                    else -> ""
                },
                style = type.bodySm.copy(color = colors.textMuted),
                contentAlignment = Alignment.TopStart,
            )
        }
        Box(Modifier.size(width = 48.dp, height = 40.dp).offset(x = 16.dp), contentAlignment = Alignment.Center) {
            if (view.unchecked) {
                IconButton(onClick = onCheck, modifier = Modifier.requiredSize(48.dp)) {
                    if (view.asking) {
                        CircularProgressIndicator(Modifier.size(16.dp), color = colors.textSecondary, strokeWidth = 2.dp)
                    } else {
                        Icon(
                            Icons.Filled.Refresh,
                            stringResource(R.string.settings_link_device_check_again),
                            Modifier.size(16.dp),
                            tint = colors.textSecondary,
                        )
                    }
                }
            }
        }
    }
}

/** How wide the screen is for the words on it. */
@Composable
private fun roomForWords(): Float = LocalConfiguration.current.let { it.screenWidthDp / it.fontScale }

@Composable
private fun CodeBox(code: PairingCode?, copy: CopyState, onCopy: (String) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val hint = stringResource(R.string.settings_link_device_manual_code_hint)
    val failed = stringResource(R.string.settings_link_device_copy_failed)
    val words = listOf(stringResource(R.string.settings_common_copy), stringResource(R.string.settings_common_copied))
    val copied = copy == CopyState.COPIED
    val word = words[if (copied) 1 else 0]
    val showWord = roomForWords() >= if (words.any { it.length > LONG_COPY_CHARS }) 360 else 300
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        ChangingWords(
            words = listOf(hint, failed),
            showing = if (copy == CopyState.FAILED) failed else hint,
            style = type.bodySm.copy(color = if (copy == CopyState.FAILED) colors.gold else colors.textSecondary),
            contentAlignment = Alignment.TopStart,
        )
        Row(
            Modifier.fillMaxWidth().heightIn(min = 52.dp)
                .background(colors.sunken, SoulbeetShapes.sm)
                .border(1.dp, colors.borderDefault, SoulbeetShapes.sm)
                .padding(start = 12.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (code == null) return@Row
            val text = code.manualCode.let { if ('-' in it) it else formatManualCode(it) }
            Box(Modifier.weight(1f)) {
                SelectionContainer {
                    Text(
                        text,
                        Modifier.testTag("link-device-code"),
                        style = type.monoSm.copy(
                            fontSize = 22.sp,
                            lineHeight = 28.sp,
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 0.08.em,
                        ),
                        color = colors.textPrimary,
                    )
                }
            }
            val tint = if (copied) colors.leafText else colors.textSecondary
            TextButton(
                onClick = { onCopy(text) },
                shape = SoulbeetShapes.sm,
                contentPadding = PaddingValues(horizontal = 12.dp),
                modifier = Modifier.heightIn(min = 48.dp).semantics { if (!showWord) contentDescription = word },
            ) {
                Icon(if (copied) Icons.Filled.Check else Icons.Filled.ContentCopy, null, Modifier.size(16.dp), tint = tint)
                if (showWord) {
                    Spacer(Modifier.width(6.dp))
                    ChangingWords(
                        words = words,
                        showing = word,
                        style = type.bodySm.copy(fontWeight = FontWeight.SemiBold, color = tint),
                        contentAlignment = Alignment.CenterStart,
                    )
                }
            }
        }
    }
}

/** False when Android refuses, and the listener has to select the code. */
private fun copyCode(context: Context, label: String, code: String): Boolean = runCatching {
    val clip = ClipData.newPlainText(label, code)
    // Android shows what was copied, but not something marked so.
    clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
    context.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
}.isSuccess

/** Leaving on the left, the one next step on the right, whatever happened. */
@Composable
private fun Actions(view: LinkDeviceView, onClose: () -> Unit, onAgain: () -> Unit, onDone: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val isLinked = view.phase is LinkPhase.Linked
    val isFailed = view.phase is LinkPhase.Failed
    val isNext = isLinked || isFailed || view.phase == LinkPhase.Expired || view.phase == LinkPhase.Cancelled
    val blocked = view.phase == LinkPhase.Creating || (isFailed && view.leftSecs > 0)
    val generate = stringResource(R.string.settings_link_device_generate_new)
    val retry = stringResource(R.string.downloads_try_again)
    val compact = roomForWords() < 360
    val words = LocalSoulbeetTypography.current.body
        .copy(fontSize = if (compact) 13.sp else 15.sp, fontWeight = FontWeight.SemiBold)
    val container = if (isNext) colors.leafSolid else colors.surfaceHigh
    val content = if (isNext) colors.leafInk else colors.textPrimary
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TextButton(
            onClick = if (isLinked) onAgain else onClose,
            contentPadding = PaddingValues(horizontal = 12.dp),
            modifier = Modifier.offset(x = (-12).dp).heightIn(min = 48.dp),
        ) {
            Text(
                stringResource(if (isLinked) R.string.settings_link_device_link_another else R.string.android_common_cancel),
                style = words,
                color = colors.textSecondary,
            )
        }
        Button(
            onClick = if (isLinked) onDone else onAgain,
            enabled = !blocked,
            shape = SoulbeetShapes.full,
            border = if (isNext) null else BorderStroke(1.dp, colors.borderDefault),
            contentPadding = PaddingValues(horizontal = if (compact) 12.dp else 16.dp, vertical = 8.dp),
            colors = ButtonDefaults.buttonColors(
                containerColor = container,
                contentColor = content,
                disabledContainerColor = container,
                disabledContentColor = content,
            ),
            modifier = Modifier.heightIn(min = 48.dp).alpha(if (blocked) 0.6f else 1f),
        ) {
            if (isLinked) {
                Text(stringResource(R.string.android_common_done), style = words)
            } else {
                if (!compact) {
                    Icon(Icons.Filled.Refresh, contentDescription = null, Modifier.size(16.dp))
                    Spacer(Modifier.width(8.dp))
                }
                ChangingWords(
                    words = listOf(generate, retry),
                    showing = if (isFailed) retry else generate,
                    style = words,
                    contentAlignment = Alignment.CenterStart,
                )
            }
        }
    }
}
