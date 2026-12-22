package org.soulbeet.app.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.constrainHeight
import androidx.compose.ui.unit.constrainWidth
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.collectLatest
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

/** What stands above a sign-in button. */
sealed interface SignInMessage {
    val text: String

    data class Failure(override val text: String) : SignInMessage
    data class Warning(override val text: String) : SignInMessage
    data class Hint(override val text: String) : SignInMessage
}

/**
 * The place above a sign-in button. It is always as high as the longest message of [room], so
 * nothing moves when one comes or goes.
 */
@Composable
fun SignInMessagePlace(shown: SignInMessage?, room: List<SignInMessage>, modifier: Modifier = Modifier) {
    OneCell(
        others = { (room - setOfNotNull(shown)).forEach { MessageBox(it) } },
        contentAlignment = Alignment.BottomCenter,
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = 8.dp)
            .heightIn(min = 52.dp),
    ) {
        if (shown != null) {
            Box(Modifier.semantics { liveRegion = LiveRegionMode.Polite }) { MessageBox(shown) }
        }
    }
}

@Composable
private fun MessageBox(message: SignInMessage) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    if (message is SignInMessage.Hint) {
        Text(
            text = message.text,
            style = style,
            color = colors.textSecondary,
            textAlign = TextAlign.Center,
            modifier = Modifier.fillMaxWidth(),
        )
        return
    }
    val failed = message is SignInMessage.Failure
    val ink = if (failed) colors.crimsonText else colors.gold
    Surface(
        color = if (failed) colors.crimsonSurface else colors.goldSurface,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, if (failed) colors.crimsonSolid.copy(alpha = 0.4f) else colors.gold.copy(alpha = 0.45f)),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = if (failed) Icons.Outlined.ErrorOutline else Icons.Filled.Warning,
                contentDescription = null,
                tint = ink,
                modifier = Modifier
                    .padding(top = 1.dp)
                    .size(16.dp),
            )
            Text(text = message.text, style = style, color = ink)
        }
    }
}

@Composable
private fun ButtonWords(text: String, ink: Color, lead: (@Composable () -> Unit)? = null) {
    Row(
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (lead != null) Box(Modifier.size(18.dp)) { lead() }
        Text(text = text, style = LocalSoulbeetTypography.current.body, color = ink, textAlign = TextAlign.Center)
    }
}

/**
 * A full-width button that starts a sign-in. Its size never follows its words, and while it works
 * it stays whole and takes no second press.
 */
@Composable
fun SignInButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    /** What it says while it works, now or at another time. */
    workingLabels: List<String> = emptyList(),
    working: String? = null,
    /** The last attempt with this button failed. */
    failed: Boolean = false,
    enabled: Boolean = true,
    filled: Boolean = true,
    /** The colour of an outlined button's border, icon and words. */
    accent: Color? = null,
) {
    val colors = LocalSoulbeetColors.current
    val ink = when {
        !enabled -> colors.textDisabled
        filled -> colors.leafInk
        else -> accent ?: colors.textPrimary
    }
    val again = stringResource(R.string.auth_try_again)
    Button(
        onClick = { if (working == null) onClick() },
        enabled = enabled,
        shape = SoulbeetShapes.full,
        border = if (filled) null else BorderStroke(1.dp, accent?.copy(alpha = 0.55f) ?: colors.borderDefault),
        colors = ButtonDefaults.buttonColors(
            containerColor = if (filled) colors.leafSolid else Color.Transparent,
            disabledContainerColor = if (filled) colors.surfaceHigh else Color.Transparent,
        ),
        elevation = null,
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 52.dp),
    ) {
        OneCell(
            others = {
                if (working != null || failed) ButtonWords(label, ink, lead = icon?.let { {} })
                if (workingLabels.isNotEmpty() && (working != null || !failed)) ButtonWords(again, ink)
                (workingLabels - setOfNotNull(working)).forEach { ButtonWords(it, ink, lead = {}) }
            },
            contentAlignment = Alignment.Center,
        ) {
            when {
                working != null -> ButtonWords(working, ink) {
                    CircularProgressIndicator(color = ink, strokeWidth = 2.dp, modifier = Modifier.size(18.dp))
                }
                failed -> ButtonWords(again, ink)
                else -> ButtonWords(
                    text = label,
                    ink = ink,
                    lead = icon?.let {
                        { Icon(imageVector = it, contentDescription = null, tint = ink, modifier = Modifier.size(18.dp)) }
                    },
                )
            }
        }
    }
}

/**
 * The row under the browser button that tells when the server did not say which other ways to sign
 * in it has. It keeps its height, and the words of its button give way where the sentence would
 * need a third line beside them.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SignInOptionsRow(loading: Boolean, failed: Boolean, onRetry: () -> Unit, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val failedText = stringResource(R.string.auth_options_failed)
    val loadingText = stringResource(R.string.auth_loading_options)
    val retry = stringResource(R.string.auth_retry_options)
    val retryStyle = type.bodySm.copy(fontWeight = FontWeight.SemiBold)
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val width = constraints.maxWidth
        val (withWords, height) = with(density) {
            fun measure(text: String, room: Int) =
                measurer.measure(text, type.bodySm, constraints = Constraints(maxWidth = room.coerceAtLeast(0)))
            val words = measurer.measure(retry, retryStyle).size.width
            val besideWords = width - words - (18 + 8 + 12).dp.roundToPx()
            val withWords = measure(failedText, besideWords).lineCount <= 2
            val room = if (withWords) besideWords else width - 48.dp.roundToPx()
            withWords to maxOf(
                48.dp,
                measure(failedText, room).size.height.toDp(),
                measure(loadingText, room - 24.dp.roundToPx()).size.height.toDp(),
            )
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(height),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (loading && !failed) {
                CircularProgressIndicator(
                    color = colors.textSecondary,
                    strokeWidth = 2.dp,
                    modifier = Modifier
                        .padding(end = 8.dp)
                        .size(16.dp),
                )
            }
            if (loading || failed) {
                Text(
                    text = if (loading) loadingText else failedText,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { liveRegion = LiveRegionMode.Polite },
                )
            }
            if (failed) {
                TooltipBox(
                    positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
                    tooltip = { if (!withWords) PlainTooltip { Text(retry) } },
                    state = rememberTooltipState(),
                ) {
                    Row(
                        modifier = Modifier
                            .clip(SoulbeetShapes.sm)
                            .clickable(role = Role.Button) { if (!loading) onRetry() }
                            .heightIn(min = 48.dp)
                            .widthIn(min = 48.dp)
                            .then(if (withWords) Modifier.padding(start = 12.dp) else Modifier.semantics { contentDescription = retry }),
                        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (loading) {
                            CircularProgressIndicator(
                                color = colors.textPrimary,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(18.dp),
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Filled.Refresh,
                                contentDescription = null,
                                tint = colors.textPrimary,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                        if (withWords) Text(text = retry, style = retryStyle, color = colors.textPrimary)
                    }
                }
            }
        }
    }
}

/** A field with its message and button. While typing, all three stay in sight above the keyboard. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun SignInStep(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    val requester = remember { BringIntoViewRequester() }
    var typing by remember { mutableStateOf(false) }
    val keyboard = WindowInsets.ime
    val density = LocalDensity.current
    LaunchedEffect(typing) {
        if (typing) snapshotFlow { keyboard.getBottom(density) }.collectLatest { requester.bringIntoView() }
    }
    Column(
        modifier = modifier
            .bringIntoViewRequester(requester)
            .onFocusChanged { typing = it.hasFocus },
        content = content,
    )
}

/** As large as the largest of [others] and [content], and shows [content] only. */
@Composable
internal fun OneCell(
    others: @Composable () -> Unit,
    contentAlignment: Alignment,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Layout(
        contents = listOf({ Box(Modifier.clearAndSetSemantics {}) { others() } }, content),
        modifier = modifier,
    ) { (room, shown), constraints ->
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val reserved = room.map { it.measure(loose) }
        val placed = shown.map { it.measure(loose) }
        val size = IntSize(
            constraints.constrainWidth((reserved + placed).maxOfOrNull { it.width } ?: 0),
            constraints.constrainHeight((reserved + placed).maxOfOrNull { it.height } ?: 0),
        )
        layout(size.width, size.height) {
            placed.forEach { it.place(contentAlignment.align(IntSize(it.width, it.height), size, layoutDirection)) }
        }
    }
}
