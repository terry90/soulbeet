package org.soulbeet.app.ui.screens

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.PersistableBundle
import android.os.SystemClock
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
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
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.LinkOff
import androidx.compose.material.icons.filled.QrCode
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
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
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
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.VerbatimTtsAnnotation
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withAnnotation
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.WriterException
import com.google.zxing.common.BitMatrix
import com.google.zxing.qrcode.QRCodeWriter
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.soulbeet.app.R
import org.soulbeet.app.data.DevicePairingController.Companion.formatManualCode
import org.soulbeet.app.data.LinkDeviceSession
import org.soulbeet.app.data.LinkDeviceState
import org.soulbeet.app.data.LinkDeviceView
import org.soulbeet.app.data.LinkNews
import org.soulbeet.app.data.LinkPhase
import org.soulbeet.app.data.PairingCode
import org.soulbeet.app.data.PairingFailure
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.SheetContent
import org.soulbeet.core.isLoopbackAddress
import java.util.Locale

private enum class CopyState { IDLE, COPIED, FAILED }

private const val COPIED_MS = 2_000L

/** How long a code lasts, for the words of a sheet that has not had one yet. */
private const val USUAL_SECS = 90L

/** As long to read as a time to wait gets, 0:48. */
private const val WIDE_SECS = 48L

/** Longer words leave no room for the code on the narrowest phones. */
private const val LONG_COPY_CHARS = 9

/** Lower screens, as of a phone on its side, get a smaller tile beside the code. */
private const val LOW_DP = 480
private const val BESIDE_DP = 480

/** The second tap on a button that closed a sheet is not meant for what lay under it. */
private const val UNCOVERED_MS = 500L

// Light around dark squares, whatever the theme, so that cameras find them at once.
private val QrPaper = Color(0xFFF6F2FB)
private val QrInk = Color(0xFF0F0518)

/**
 * Link a Device in every state. All of them lie in the same places, so neither the sheet nor its
 * two buttons move when a code arrives, ends or links a device. Only the title, Close and the
 * buttons stay while the rest scrolls, so that large words leave room for the code.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LinkDeviceSheet(
    state: LinkDeviceState,
    onClose: () -> Unit,
    onAgain: () -> Unit,
    onCheck: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val view = state.view
    val context = LocalContext.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val scope = rememberCoroutineScope()
    // With its movement, so that a second tap still finds this sheet.
    val leave: () -> Unit = {
        scope.launch { sheetState.hide() }.invokeOnCompletion { if (!sheetState.isVisible) onClose() }
    }
    var copy by remember(view.code) { mutableStateOf(CopyState.IDLE) }
    var said by remember { mutableStateOf<Said>(Said.News(view.news)) }
    LaunchedEffect(view.news) { said = Said.News(view.news) }
    LaunchedEffect(view.code, copy) {
        if (copy == CopyState.COPIED) {
            delay(COPIED_MS)
            copy = CopyState.IDLE
            if (said == Said.Copied) said = Said.News(LinkNews.NOTHING)
        }
    }
    val squares = remember(view.code) { view.code?.let { qrSquares(it.qrUri) } }
    val typeOnly = view.code != null && squares == null
    val ended = !view.phase.isOpen
    val head = headOf(view.phase, state.username, view.lastsSecs, view.leftSecs, typeOnly)
    val title = stringResource(head.title)
    val label = stringResource(R.string.settings_link_device_title)

    ModalBottomSheet(
        onDismissRequest = onClose,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        KeepScreenOn(view.phase.isOpen)
        val focus = remember { LostFocus() }
        LaunchedEffect(view.code == null, view.unchecked) { focus.moveToHeading() }
        SheetContent(Modifier.semantics { paneTitle = title }.onFocusChanged { focus.moved(it.hasFocus) }) {
            Announcement(spoken(view, said))
            TitleRow(title, focus.heading, leave)
            Box(Modifier.fillMaxWidth().weight(1f, fill = false)) {
                CodeLayout(
                    state = state,
                    squares = squares,
                    copy = copy,
                    onCopy = {
                        val copied = copyCode(context, label, it)
                        copy = if (copied) CopyState.COPIED else CopyState.FAILED
                        said = if (copied) Said.Copied else Said.NotCopied
                    },
                    onCheck = onCheck,
                    modifier = Modifier
                        .then(if (ended) Modifier.gone() else Modifier)
                        .verticalScroll(rememberScrollState(), enabled = !ended)
                        .padding(start = 20.dp, top = 4.dp, end = 20.dp, bottom = 16.dp),
                )
                if (ended) Ended(view, state.username, head, Modifier.matchParentSize())
            }
            HorizontalDivider(color = colors.borderSubtle)
            Actions(view, leave, onAgain)
        }
    }
}

private val LinkPhase.isOpen: Boolean
    get() = this == LinkPhase.Creating || this == LinkPhase.Live || this == LinkPhase.Checking

/** A code is no use on a phone that went dark. */
@Composable
private fun KeepScreenOn(isOn: Boolean) {
    val window = LocalView.current
    DisposableEffect(window, isOn) {
        window.keepScreenOn = isOn
        onDispose { window.keepScreenOn = false }
    }
}

/** Focus goes to the heading when the button that had it is gone with the code. */
private class LostFocus {
    val heading = FocusRequester()
    private var hadFocus = false
    private var hasFocus = false

    fun moved(hasFocus: Boolean) {
        this.hasFocus = hasFocus
        hadFocus = hadFocus || hasFocus
    }

    suspend fun moveToHeading() {
        // Compose tells about the lost focus at the end of the frame.
        withFrameNanos {}
        withFrameNanos {}
        if (hadFocus && !hasFocus) heading.requestFocus()
    }
}

/**
 * [onPress], but not for a tap right after a sheet over it is gone, which was meant for a button of
 * that sheet.
 */
@Composable
internal fun onceUncovered(isCovered: Boolean, onPress: () -> Unit): () -> Unit {
    var uncovered by remember { mutableLongStateOf(-UNCOVERED_MS) }
    DisposableEffect(isCovered) {
        onDispose { if (isCovered) uncovered = SystemClock.uptimeMillis() }
    }
    return { if (!isCovered && SystemClock.uptimeMillis() - uncovered >= UNCOVERED_MS) onPress() }
}

/** Keeps the size of what nobody sees or reads now. */
private fun Modifier.gone(): Modifier = alpha(0f).clearAndSetSemantics {}

/** What a screen reader said last: news of the code, or what became of copying it. */
private sealed interface Said {
    data class News(val news: LinkNews) : Said
    data object Copied : Said
    data object NotCopied : Said
}

/** What a screen reader says by itself. */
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
private fun spoken(view: LinkDeviceView, said: Said): String = when (said) {
    Said.Copied -> stringResource(R.string.settings_common_copied)
    Said.NotCopied -> stringResource(R.string.settings_link_device_copy_failed)
    is Said.News -> when (said.news) {
        LinkNews.CREATING -> stringResource(R.string.settings_link_device_generating)
        LinkNews.READY -> stringResource(R.string.settings_link_device_ready)
        LinkNews.LAST_SECONDS -> stringResource(R.string.settings_link_device_expires_soon)
        LinkNews.UNCHECKED -> stringResource(R.string.settings_link_device_check_failed)
        LinkNews.OVER -> outcomeWords(view)
        LinkNews.NOTHING -> ""
    }
}

/** Without the heading, which is the name of the sheet and heard as soon as it changes. */
@Composable
private fun outcomeWords(view: LinkDeviceView): String = when (val phase = view.phase) {
    is LinkPhase.Linked -> linkedTo(phase.device)
    // Nor the time, which would be read again every second.
    is LinkPhase.Failed -> if (view.leftSecs > 0) "" else failureText(phase.failure, 0)
    else -> ""
}

@Composable
private fun linkedTo(device: String?): String = if (device.isNullOrBlank()) {
    stringResource(R.string.settings_link_device_connected_generic)
} else {
    stringResource(R.string.settings_link_device_connected_to, device.trim())
}

private fun minutes(secs: Long): String = String.format(Locale.ROOT, "%d:%02d", secs / 60, secs % 60)

@Composable
private fun failureText(failure: PairingFailure, leftSecs: Long): String = when (failure) {
    is PairingFailure.TooMany -> if (leftSecs > 0) {
        stringResource(R.string.settings_link_device_too_many_wait, minutes(leftSecs))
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

private val Titles = listOf(
    R.string.settings_link_device_title,
    R.string.settings_link_device_linked_title,
    R.string.settings_link_device_expired_title,
    R.string.settings_link_device_revoked_title,
    R.string.settings_link_device_failed_title,
)

@Composable
private fun TitleRow(title: String, focus: FocusRequester, onClose: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.titleMd
    val line = with(LocalDensity.current) { style.lineHeight.toDp() }
    // Over the sentence, which the target of Close reaches into.
    Row(Modifier.fillMaxWidth().zIndex(1f).padding(horizontal = 20.dp)) {
        Box(Modifier.weight(1f)) {
            Titles.map { stringResource(it) }.filter { it != title }.forEach {
                Text(it, Modifier.gone(), style = style)
            }
            Text(
                title,
                Modifier.focusRequester(focus).focusable().semantics { heading() },
                style = style,
                color = colors.textPrimary,
            )
        }
        // The cross, not its target, ends on the line of the code, level with the title.
        Box(Modifier.size(width = 48.dp, height = line).offset(x = 17.dp), contentAlignment = Alignment.Center) {
            IconButton(onClick = onClose, modifier = Modifier.requiredSize(48.dp)) {
                Icon(
                    Icons.Filled.Close,
                    stringResource(R.string.android_common_close),
                    tint = colors.textSecondary,
                )
            }
        }
    }
}

/** [others] can take its place, so it keeps the height of the longest. */
@Composable
private fun Sentence(text: String, others: List<String> = emptyList()) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    val strong = SpanStyle(color = colors.textPrimary, fontWeight = FontWeight.SemiBold)
    Box {
        others.filter { it != text }.forEach { Text(withStrong(it, strong), Modifier.gone(), style = style) }
        Text(withStrong(text, strong), style = style, color = colors.textSecondary)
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

/** The sentence of a code that ended, and what became of it in the middle of the room below. */
@Composable
private fun Ended(view: LinkDeviceView, username: String, head: Head, modifier: Modifier) {
    // The end of a wait has other words.
    val others = listOf(WIDE_SECS, 0L).map { headOf(view.phase, username, view.lastsSecs, it, typeOnly = false).text }
    Column(
        modifier.verticalScroll(rememberScrollState()).padding(start = 20.dp, top = 4.dp, end = 20.dp, bottom = 16.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        Sentence(head.text, others)
        Outcome(view.phase, Modifier.fillMaxWidth().padding(top = 16.dp))
        Spacer(Modifier)
    }
}

@Composable
private fun Outcome(phase: LinkPhase, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val (icon, tint, circle) = when (phase) {
        is LinkPhase.Linked -> Triple(Icons.Filled.Check, colors.leafText, colors.leafSurface)
        LinkPhase.Expired -> Triple(Icons.Filled.Schedule, colors.textSecondary, colors.surfaceHigh)
        is LinkPhase.Failed -> Triple(Icons.Filled.WarningAmber, colors.gold, colors.goldSurface)
        else -> Triple(Icons.Filled.LinkOff, colors.textSecondary, colors.surfaceHigh)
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
    val low = LocalConfiguration.current.screenHeightDp < LOW_DP
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val beside = low && maxWidth >= BESIDE_DP.dp
        Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
            val ways = listOf(true, false).map { headOf(LinkPhase.Live, state.username, 0, 0, typeOnly = it).text }
            Sentence(ways[if (state.view.code != null && squares == null) 0 else 1], ways)
            // Before the code, so that no phone is too small to show it.
            if (state.isOpenHttp) Warning(R.string.settings_link_device_http_warning)
            if (remember(state.address) { isLoopbackAddress(state.address) }) {
                Warning(R.string.settings_link_device_loopback)
            }
            if (beside) {
                Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                    QrTile(state.view, squares, low)
                    CodeColumn(state, typeOnly = squares == null, copy, onCopy, onCheck, Modifier.weight(1f))
                }
            } else {
                QrTile(state.view, squares, low, Modifier.align(Alignment.CenterHorizontally))
                CodeColumn(state, typeOnly = squares == null, copy, onCopy, onCheck)
            }
        }
    }
}

@Composable
private fun CodeColumn(
    state: LinkDeviceState,
    typeOnly: Boolean,
    copy: CopyState,
    onCopy: (String) -> Unit,
    onCheck: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(modifier, verticalArrangement = Arrangement.spacedBy(16.dp)) {
        Countdown(state.view, onCheck)
        CodeBox(state.view.code, typeOnly, copy, onCopy)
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
private fun Warning(@StringRes text: Int) {
    val colors = LocalSoulbeetColors.current
    Row(
        Modifier.fillMaxWidth().background(colors.goldSurface, SoulbeetShapes.sm)
            .border(1.dp, colors.gold.copy(alpha = 0.35f), SoulbeetShapes.sm)
            .padding(12.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(Icons.Filled.WarningAmber, contentDescription = null, Modifier.size(18.dp), tint = colors.gold)
        Text(stringResource(text), style = LocalSoulbeetTypography.current.bodySm, color = colors.gold)
    }
}

/** On a [low] screen the whole tile must still fit between title and buttons. */
@Composable
private fun QrTile(view: LinkDeviceView, squares: BitMatrix?, low: Boolean, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val alt = stringResource(R.string.settings_link_device_qr_alt)
    Box(
        modifier.testTag("link-device-tile").size(if (low) 168.dp else 208.dp)
            .background(if (squares != null) QrPaper else colors.sunken, RoundedCornerShape(14.dp)),
        contentAlignment = Alignment.Center,
    ) {
        when {
            squares != null -> Canvas(
                Modifier.size(if (low) 144.dp else 180.dp).semantics {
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
                color = colors.textSecondary,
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
    val color = if (view.leftSecs > LinkDeviceSession.LAST_SECS) colors.leafText else colors.gold
    val waiting = stringResource(R.string.settings_link_device_waiting)
    val failed = stringResource(R.string.settings_link_device_check_failed)
    val track = colors.borderDefault
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Canvas(Modifier.size(40.dp)) {
            val stroke = Stroke(3.2.dp.toPx(), cap = StrokeCap.Round)
            val edge = stroke.width / 2
            val area = Size(size.width - 2 * edge, size.height - 2 * edge)
            drawArc(track, 0f, 360f, false, Offset(edge, edge), area, style = stroke)
            if (runs) {
                val left = view.leftSecs.toFloat() / view.lastsSecs.coerceAtLeast(1)
                drawArc(color, -90f, 360f * left.coerceIn(0f, 1f), false, Offset(edge, edge), area, style = stroke)
            }
        }
        // Time and line are one block, so that its middle is that of the ring.
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
            val line = when {
                view.unchecked -> failed
                runs -> waiting
                else -> null
            }
            val time = stringResource(R.string.settings_link_device_countdown_remaining, minutes(view.leftSecs))
            for (text in listOf(waiting, failed)) {
                Column(if (text == line) Modifier else Modifier.gone()) {
                    Text(
                        if (runs) time else "",
                        style = type.monoSm.copy(
                            fontSize = 14.sp,
                            lineHeight = 20.sp,
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 0.em,
                        ),
                        color = color,
                    )
                    Text(text, style = type.bodySm, color = colors.textMuted)
                }
            }
        }
        Box(Modifier.size(width = 48.dp, height = 40.dp).offset(x = 18.5.dp), contentAlignment = Alignment.Center) {
            if (view.unchecked) {
                val name = stringResource(R.string.settings_link_device_check_again)
                IconButton(
                    onClick = onCheck,
                    modifier = Modifier.requiredSize(48.dp).semantics { contentDescription = name },
                ) {
                    if (view.asking) {
                        CircularProgressIndicator(Modifier.size(16.dp), color = colors.textSecondary, strokeWidth = 2.dp)
                    } else {
                        Icon(Icons.Filled.Refresh, contentDescription = null, Modifier.size(16.dp), tint = colors.textSecondary)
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
private fun CodeBox(code: PairingCode?, typeOnly: Boolean, copy: CopyState, onCopy: (String) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val rules = stringResource(R.string.settings_link_device_code_rules)
    val whole = "${stringResource(R.string.settings_link_device_manual_code_hint)} $rules"
    val failed = stringResource(R.string.settings_link_device_copy_failed)
    val hint = when {
        copy == CopyState.FAILED -> failed
        code != null && typeOnly -> rules
        else -> whole
    }
    val words = listOf(stringResource(R.string.settings_common_copy), stringResource(R.string.settings_common_copied))
    val copied = copy == CopyState.COPIED
    val word = words[if (copied) 1 else 0]
    val showWord = roomForWords() >= if (words.any { it.length > LONG_COPY_CHARS }) 360 else 300
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        ChangingWords(
            words = listOf(whole, rules, failed),
            showing = hint,
            style = type.bodySm.copy(color = if (copy == CopyState.FAILED) colors.gold else colors.textSecondary),
            contentAlignment = Alignment.BottomStart,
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
            CodeText(text, Modifier.weight(1f))
            val tint = if (copied) colors.leafText else colors.textSecondary
            TextButton(
                onClick = { onCopy(text) },
                shape = SoulbeetShapes.sm,
                colors = ButtonDefaults.textButtonColors(contentColor = tint),
                contentPadding = PaddingValues(horizontal = 12.dp),
                modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    .semantics { if (!showWord) contentDescription = word },
            ) {
                val icon = if (copied) Icons.Filled.Check else Icons.Filled.ContentCopy
                if (showWord) {
                    ChangingWords(
                        words,
                        word,
                        style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                        contentAlignment = Alignment.CenterStart,
                        icon = icon,
                    )
                } else {
                    Icon(icon, contentDescription = null, Modifier.size(18.dp))
                }
            }
        }
    }
}

/** On one line whatever its size, and read character by character. */
@OptIn(ExperimentalTextApi::class)
@Composable
private fun CodeText(code: String, modifier: Modifier) {
    val style = LocalSoulbeetTypography.current.monoSm.copy(
        fontSize = 22.sp,
        lineHeight = 28.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = 0.08.em,
    )
    val measurer = rememberTextMeasurer()
    BoxWithConstraints(modifier) {
        val width = measurer.measure(code, style, softWrap = false).size.width
        val scale = (constraints.maxWidth / (width + 1f)).coerceAtMost(1f)
        // In pixels, because Android enlarges small letters more than big ones.
        val size = with(LocalDensity.current) { (style.fontSize.toPx() * scale).toSp() }
        SelectionContainer {
            Text(
                buildAnnotatedString {
                    withAnnotation(VerbatimTtsAnnotation(code.filter(Char::isLetterOrDigit))) { append(code) }
                },
                Modifier.testTag("link-device-code"),
                style = style.copy(fontSize = size),
                color = LocalSoulbeetColors.current.textPrimary,
                softWrap = false,
            )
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

/**
 * The left button always leaves and the right one always makes a code, so a tap on its way when a
 * device links or a code ends does what it was meant to.
 */
@Composable
private fun Actions(view: LinkDeviceView, onLeave: () -> Unit, onAgain: () -> Unit) {
    val leave = listOf(R.string.android_common_cancel, R.string.android_common_done).map { stringResource(it) }
    val make = listOf(
        R.string.settings_link_device_generate_new,
        R.string.downloads_try_again,
        R.string.settings_link_device_link_another,
    ).map { stringResource(it) }
    val usual = LocalSoulbeetTypography.current.body.copy(fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    BoxWithConstraints(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp)) {
        // What is left for the words beside the other one, both paddings, the gap and the icon.
        fun roomWith(style: TextStyle, around: Dp) = constraints.maxWidth -
            leave.maxOf { measurer.measure(it, style).size.width } - with(density) { around.roundToPx() }
        val compact = roomForWords() < 360 ||
            roomWith(usual, 90.dp).let { room -> make.any { measurer.measure(it, usual).size.width > room } }
        val style = if (compact) usual.copy(fontSize = 13.sp) else usual
        val room = roomWith(style, if (compact) 56.dp else 90.dp)
        val fits = make.all { words ->
            words.split(' ').all { measurer.measure(it, style).size.width <= room } &&
                measurer.measure(words, style, constraints = Constraints(maxWidth = room.coerceAtLeast(0))).lineCount <= 2
        }
        if (fits) {
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Leave(view, leave, style, Alignment.CenterStart, onLeave, Modifier.offset(x = (-12).dp))
                Make(view, make, style, compact, onAgain, Modifier.weight(1f, fill = false))
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Make(view, make, style, compact, onAgain, Modifier.fillMaxWidth())
                Leave(view, leave, style, Alignment.Center, onLeave, Modifier.fillMaxWidth())
            }
        }
    }
}

@Composable
private fun Leave(
    view: LinkDeviceView,
    words: List<String>,
    style: TextStyle,
    alignment: Alignment,
    onLeave: () -> Unit,
    modifier: Modifier,
) {
    TextButton(
        onClick = onLeave,
        colors = ButtonDefaults.textButtonColors(contentColor = LocalSoulbeetColors.current.textSecondary),
        contentPadding = PaddingValues(horizontal = 12.dp),
        modifier = modifier.heightIn(min = 48.dp),
    ) {
        val showing = words[if (view.phase is LinkPhase.Linked) 1 else 0]
        ChangingWords(words, showing, style = style, contentAlignment = alignment)
    }
}

@Composable
private fun Make(
    view: LinkDeviceView,
    words: List<String>,
    style: TextStyle,
    compact: Boolean,
    onAgain: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val isLinked = view.phase is LinkPhase.Linked
    val isFailed = view.phase is LinkPhase.Failed
    val isNext = isFailed || view.phase == LinkPhase.Expired || view.phase == LinkPhase.Cancelled
    val isHeld = view.phase == LinkPhase.Creating || (isFailed && view.leftSecs > 0)
    val container = if (isNext) colors.leafSolid else colors.surfaceHigh
    val content = if (isNext) colors.leafInk else colors.textPrimary
    Button(
        onClick = onAgain,
        enabled = !isHeld,
        shape = SoulbeetShapes.full,
        border = if (isNext) null else BorderStroke(1.dp, colors.borderDefault),
        contentPadding = PaddingValues(horizontal = if (compact) 12.dp else 16.dp, vertical = 8.dp),
        colors = ButtonDefaults.buttonColors(
            containerColor = container,
            contentColor = content,
            disabledContainerColor = container,
            disabledContentColor = content,
        ),
        modifier = modifier.heightIn(min = 48.dp).alpha(if (isHeld) 0.5f else 1f),
    ) {
        ChangingWords(
            words = words,
            showing = words[if (isLinked) 2 else if (isFailed) 1 else 0],
            style = style.copy(textAlign = TextAlign.Center),
            icon = (if (isLinked) Icons.Filled.QrCode else Icons.Filled.Refresh).takeUnless { compact },
        )
    }
}
