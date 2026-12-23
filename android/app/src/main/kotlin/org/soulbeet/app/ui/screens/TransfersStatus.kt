package org.soulbeet.app.ui.screens

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Sensors
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.changedToDown
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.FirstBaseline
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.roundToInt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiFreshness

/** A press is seen at least this long, also when its attempt fails at once. */
private const val RETRY_SHOWS_MS = 1_000L

/** How long a press may still be meant for what stood there before. */
private const val SETTLES_MS = 500L

/** Asks for the list again, once at a time. */
@Stable
internal class ListRetry(private val scope: CoroutineScope, private val attempt: () -> (suspend () -> Unit)) {
    var isRunning by mutableStateOf(false)
        private set

    /** Whether its button has the focus, wherever that stands. */
    var hasFocus by mutableStateOf(false)

    fun press() {
        if (isRunning) return
        isRunning = true
        scope.launch {
            try {
                coroutineScope {
                    launch { attempt()() }
                    launch { delay(RETRY_SHOWS_MS) }
                }
            } finally {
                isRunning = false
            }
        }
    }
}

@Composable
internal fun rememberListRetry(attempt: suspend () -> Unit): ListRetry {
    val scope = rememberCoroutineScope()
    val latest by rememberUpdatedState(attempt)
    return remember(scope) { ListRetry(scope) { latest } }
}

/**
 * Takes no finger on the rows right after they took the place of the message, whose button may
 * still be pressed. Nothing looks different, and scrolling works.
 */
@Composable
internal fun Modifier.settles(hasRows: Boolean): Modifier {
    var isSettled by remember { mutableStateOf(hasRows) }
    LaunchedEffect(hasRows) {
        if (hasRows) delay(SETTLES_MS)
        isSettled = hasRows
    }
    if (!hasRows || isSettled) return this
    return pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) {
                awaitPointerEvent(PointerEventPass.Initial).changes.forEach { if (it.changedToDown()) it.consume() }
            }
        }
    }
}

private val Gap = 12.dp
private val IconSize = 16.dp
private val IconGap = 6.dp
private val PillInside = 12.dp
private val Circle = 32.dp
private val Target = 48.dp

/** What the room beside the title has space for. */
private enum class StatusForm {
    FULL,

    /** The button without its words. */
    WORDS,
    ICON,
    BUTTON;

    fun Density.width(reconnecting: Int, retryNow: Int): Int = when (this@StatusForm) {
        FULL -> (IconSize + IconGap + Gap + PillInside * 2).roundToPx() + reconnecting + retryNow
        WORDS -> (IconSize + IconGap + Gap + Circle).roundToPx() + reconnecting
        ICON -> (IconSize + 8.dp + Circle).roundToPx()
        BUTTON -> Circle.roundToPx()
    }
}

/** The title takes the focus of a button that goes, and nothing else. */
internal class TitleFocus {
    val requester = FocusRequester()
    var isTaken by mutableStateOf(false)

    fun take() {
        isTaken = true
        requester.requestFocusIfPresent()
    }
}

/**
 * [title], and at the end of its row that the list below is not up to date. The status takes the
 * room that is left there and no height, so nothing moves when it comes or goes. It may reach
 * [reach] over the end of this layout.
 */
@Composable
internal fun TitleWithStatus(
    title: String,
    freshness: FfiFreshness,
    retry: ListRetry,
    reach: Dp,
    modifier: Modifier = Modifier,
    focus: TitleFocus = remember { TitleFocus() },
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    // Without a list, the message in its place says all this.
    val isShown = freshness == FfiFreshness.STALE
    val opacity by animateFloatAsState(if (isShown) 1f else 0f, tween(durationMillis = 150), label = "status")
    val measurer = rememberTextMeasurer()
    val (reconnecting, retryNow) = statusWords()
    // Focus on a button that goes would fall back to the top.
    val losesFocus = !isShown && freshness != FfiFreshness.UNANSWERED && retry.hasFocus
    SideEffect {
        if (losesFocus) {
            focus.take()
        }
    }

    SubcomposeLayout(modifier.fillMaxWidth()) { constraints ->
        val end = constraints.maxWidth + reach.roundToPx()
        // One word, with smaller letters where large ones would break it.
        val titleRoom = (end - (Gap + Circle).roundToPx()).coerceAtLeast(0)
        val large = measurer.measure(title, type.titleLg, softWrap = false).size.width + 1f
        // Large text makes small letters grow more than large ones, so the share is one of pixels.
        val size = (type.titleLg.fontSize.toPx() * minOf(1f, titleRoom / large)).toSp()
        val head = subcompose("title") {
            Text(
                text = title,
                style = type.titleLg.copy(fontSize = size),
                color = colors.textPrimary,
                modifier = Modifier
                    .focusRequester(focus.requester)
                    .onFocusChanged { if (!it.isFocused) focus.isTaken = false }
                    .focusProperties { canFocus = focus.isTaken }
                    .focusable(),
            )
        }.single().measure(Constraints(maxWidth = titleRoom))
        val said = subcompose("said") { Said(freshness) }.single().measure(Constraints())

        val status = if (opacity > 0f || isShown) {
            val room = end - head.width - Gap.roundToPx()
            val (first, second) = listOf(reconnecting, retryNow).map { (text, style) ->
                measurer.measure(text, style, softWrap = false).size.width
            }
            val form = StatusForm.entries.firstOrNull { with(it) { width(first, second) } <= room } ?: StatusForm.BUTTON
            subcompose("status") {
                Box(Modifier.alpha(opacity).onFocusChanged { retry.hasFocus = it.hasFocus }) {
                    Status(form, retry, isEnabled = isShown)
                }
            }.single().measure(Constraints())
        } else {
            null
        }
        layout(constraints.maxWidth, head.height) {
            head.placeRelative(0, 0)
            said.placeRelative(0, 0)
            status?.let {
                // On the capitals of the title, which are 0.7 of its size.
                val centre = head[FirstBaseline] - size.toPx() * 0.35f
                it.placeRelative(end - it.width, (centre - it.height / 2f).roundToInt())
            }
        }
    }
}

/** What the status says, and how. */
@Composable
private fun statusWords(): Pair<Pair<String, TextStyle>, Pair<String, TextStyle>> {
    val style = LocalSoulbeetTypography.current.bodySm
    return Pair(
        stringResource(R.string.downloads_reconnecting) to style.copy(fontWeight = FontWeight.Medium),
        stringResource(R.string.downloads_retry_now) to style.copy(fontWeight = FontWeight.SemiBold),
    )
}

/** For screen readers: a gone connection once, and that it is back. */
@Composable
private fun Said(freshness: FfiFreshness) {
    val wasGone = remember { mutableStateOf(false) }
    val said = when {
        freshness == FfiFreshness.STALE -> stringResource(R.string.downloads_reconnecting)
        freshness == FfiFreshness.LIVE && wasGone.value -> stringResource(R.string.settings_status_connected)
        else -> null
    }
    SideEffect {
        when (freshness) {
            FfiFreshness.STALE, FfiFreshness.UNANSWERED -> wasGone.value = true
            FfiFreshness.ASKING, FfiFreshness.OFF -> wasGone.value = false
            FfiFreshness.LIVE -> {}
        }
    }
    Box(
        Modifier
            .size(1.dp)
            .semantics {
                liveRegion = LiveRegionMode.Polite
                said?.let { contentDescription = it }
            },
    )
}

@Composable
private fun Status(form: StatusForm, retry: ListRetry, isEnabled: Boolean) {
    val colors = LocalSoulbeetColors.current
    val (reconnecting, retryNow) = statusWords()
    Row(verticalAlignment = Alignment.CenterVertically) {
        when (form) {
            StatusForm.FULL, StatusForm.WORDS -> {
                Icon(
                    imageVector = Icons.Outlined.Sensors,
                    contentDescription = null,
                    tint = colors.gold,
                    modifier = Modifier.size(IconSize),
                )
                Spacer(Modifier.width(IconGap))
                Text(
                    text = reconnecting.first,
                    style = reconnecting.second,
                    color = colors.gold,
                    softWrap = false,
                    // The live region says it.
                    modifier = Modifier.clearAndSetSemantics {},
                )
                Spacer(Modifier.width(Gap))
            }
            StatusForm.ICON -> {
                Named(reconnecting.first) {
                    Icon(
                        imageVector = Icons.Outlined.Sensors,
                        contentDescription = reconnecting.first,
                        tint = colors.gold,
                        modifier = Modifier.size(IconSize),
                    )
                }
                Spacer(Modifier.width(8.dp))
            }
            StatusForm.BUTTON -> {}
        }
        if (form == StatusForm.FULL) {
            RetryPill(retry, isEnabled, name = null) {
                Text(
                    text = retryNow.first,
                    style = retryNow.second,
                    color = colors.textPrimary,
                    softWrap = false,
                    modifier = Modifier.padding(horizontal = PillInside),
                )
            }
        } else {
            val name = if (form == StatusForm.BUTTON) "${reconnecting.first} ${retryNow.first}" else retryNow.first
            Named(name) {
                RetryPill(retry, isEnabled, name) {
                    Icon(
                        imageVector = Icons.Outlined.Refresh,
                        contentDescription = null,
                        tint = if (form == StatusForm.BUTTON) colors.gold else colors.textPrimary,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }
        }
    }
}

/** 32 dp high, in a target of 48 that reaches over what is around it. */
@Composable
private fun RetryPill(retry: ListRetry, isEnabled: Boolean, name: String?, content: @Composable () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val touches = remember { MutableInteractionSource() }
    val over = (Target - Circle) / 2
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .reachesOver(start = over, end = over, vertical = over)
            .clickable(interactionSource = touches, indication = null, enabled = isEnabled, role = Role.Button) {
                retry.press()
            }
            .semantics {
                name?.let { contentDescription = it }
                if (retry.isRunning) disabled()
            }
            .padding(over),
    ) {
        Surface(
            color = colors.surfaceHigh,
            shape = SoulbeetShapes.full,
            border = BorderStroke(1.dp, colors.borderDefault),
            modifier = Modifier.alpha(if (retry.isRunning) 0.5f else 1f),
        ) {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .height(Circle)
                    .then(if (name == null) Modifier else Modifier.width(Circle)),
            ) { content() }
        }
    }
}

/** What an icon stands for, on a long press. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Named(name: String, content: @Composable () -> Unit) {
    TooltipBox(
        positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
        tooltip = { PlainTooltip { Text(name) } },
        state = rememberTooltipState(),
    ) { content() }
}

/**
 * What stands here without a row is as high as the largest of it, so that the sheet stays where it is.
 *
 * @param cards all that can stand here besides the messages about the first list.
 */
@Composable
internal fun InPlaceOfRows(cards: List<@Composable () -> Unit>, content: @Composable () -> Unit) {
    SubcomposeLayout(Modifier.fillMaxWidth()) { constraints ->
        val all = cards + { Message(isLate = true) { Spacer(Modifier.height(Target)) } }
        val largest = subcompose("all") {
            all.forEach { Box(Modifier.clearAndSetSemantics {}) { it() } }
        }.maxOf { it.measure(constraints).height }
        val shown = subcompose("shown", content).single()
            .measure(constraints.copy(minHeight = maxOf(constraints.minHeight, largest)))
        layout(shown.width, shown.height) { shown.placeRelative(0, 0) }
    }
}

/** In place of the first list, until it came. */
@Composable
internal fun FirstList(isLate: Boolean, retry: ListRetry) = Message(isLate) { RetryButton(retry) }

@Composable
private fun Message(isLate: Boolean, button: @Composable () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val style = type.bodySm.copy(textAlign = TextAlign.Center)
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 48.dp),
    ) {
        Box(Modifier.size(44.dp), contentAlignment = Alignment.Center) {
            if (isLate) {
                Icon(Icons.Outlined.Sensors, contentDescription = null, tint = colors.gold, modifier = Modifier.size(28.dp))
            } else {
                CircularProgressIndicator(
                    color = colors.textSecondary,
                    strokeWidth = 2.5.dp,
                    modifier = Modifier.size(28.dp),
                )
            }
        }
        Spacer(Modifier.height(12.dp))
        Text(
            text = stringResource(if (isLate) R.string.downloads_reconnecting else R.string.downloads_checking),
            style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, textAlign = TextAlign.Center),
            color = colors.textPrimary,
            // A region without words of its own is not read out.
            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
        )
        if (isLate) {
            Spacer(Modifier.height(4.dp))
            Text(stringResource(R.string.downloads_waiting_for_list), style = style, color = colors.textSecondary)
            Spacer(Modifier.height(20.dp))
            button()
        }
    }
}

@Composable
private fun RetryButton(retry: ListRetry) {
    val colors = LocalSoulbeetColors.current
    Surface(
        onClick = retry::press,
        color = colors.surfaceHigh,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier
            .onFocusChanged { retry.hasFocus = it.hasFocus }
            .alpha(if (retry.isRunning) 0.5f else 1f)
            .semantics { if (retry.isRunning) disabled() },
    ) {
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier.height(Target).padding(horizontal = 20.dp),
        ) {
            Text(
                text = stringResource(R.string.downloads_retry_now),
                style = LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.SemiBold),
                color = colors.textPrimary,
            )
        }
    }
}
