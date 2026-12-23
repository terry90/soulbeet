package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.ChevronLeft
import androidx.compose.material.icons.outlined.ChevronRight
import androidx.compose.material.icons.outlined.ErrorOutline
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.data.LibraryImportActions
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.core.FfiImportCard
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiOpenSongs

internal val FfiOpenSongs.hasBoth get() = needsMatch > 0uL && failed > 0uL

/** How many songs there are of the kind that is shown. */
internal val FfiOpenSongs.total get() = count(kind)

/** Whether there is a song before or after the one that is shown. */
internal val FfiOpenSongs.hasPlace get() = total > 1uL

private fun FfiOpenSongs.count(kind: FfiOpenKind) = when (kind) {
    FfiOpenKind.NEEDS_MATCH -> needsMatch
    FfiOpenKind.FAILED -> failed
}

@Composable
internal fun kindLabel(kind: FfiOpenKind, isRegisterOnly: Boolean): String = stringResource(
    when (kind) {
        FfiOpenKind.NEEDS_MATCH ->
            if (isRegisterOnly) R.string.activity_needs_tags else R.string.downloads_state_needs_match
        FfiOpenKind.FAILED -> R.string.downloads_state_failed
    },
)

/** Which songs of an import its listener looks at, and their place among them. */
@Composable
internal fun OpenHead(
    card: FfiImportCard,
    open: FfiOpenSongs,
    isWide: Boolean,
    margin: Dp,
    actions: LibraryImportActions,
) {
    val place: (@Composable (Modifier) -> Unit)? = if (open.hasPlace) {
        { Place(open, margin, it) { forward -> actions.turn(card, forward) } }
    } else {
        null
    }
    if (!open.hasBoth) {
        val label = kindLabel(open.kind, card.isRegisterOnly)
        val needs = 26.dp + textWidth(label, headingStyle()) + 12.dp + textWidth(placeText(open), placeStyle()) +
            12.dp + 96.dp - margin
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            if (place != null && needs <= maxWidth) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    // The arrows are taller than the line they are on, by the air around it.
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    KindHeading(open.kind, label, Modifier.weight(1f))
                    place(Modifier)
                }
            } else {
                Column(Modifier.padding(top = 14.dp)) {
                    KindHeading(open.kind, label, Modifier)
                    place?.invoke(Modifier.fillMaxWidth())
                }
            }
        }
        return
    }
    val switch: @Composable (Modifier) -> Unit = { KindSwitch(card, open, it) { kind -> actions.showKind(card, kind) } }
    if (isWide) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
            modifier = Modifier.padding(top = 14.dp).fillMaxWidth(),
        ) {
            switch(Modifier.width(320.dp))
            place?.invoke(Modifier)
        }
    } else {
        Column(Modifier.padding(top = 14.dp)) {
            switch(Modifier.fillMaxWidth())
            place?.invoke(Modifier.fillMaxWidth())
        }
    }
}

@Composable
private fun headingStyle() =
    LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.SemiBold).inLinesOf(20.sp)

@Composable
private fun placeStyle() =
    LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.Medium).inLinesOf(19.5.sp)

@Composable
private fun placeText(open: FfiOpenSongs) =
    stringResource(R.string.activity_place_of, open.place.toString(), open.total.toString())

@Composable
private fun KindHeading(kind: FfiOpenKind, label: String, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val needsMatch = kind == FfiOpenKind.NEEDS_MATCH
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        modifier = modifier,
    ) {
        Icon(
            imageVector = if (needsMatch) Icons.Outlined.WarningAmber else Icons.Outlined.ErrorOutline,
            contentDescription = null,
            tint = if (needsMatch) colors.gold else colors.crimsonText,
            // The drawing starts inside its icon, the other lines at the margin.
            modifier = Modifier.offset(x = if (needsMatch) -0.75.dp else -1.5.dp).size(18.dp),
        )
        Text(
            text = label,
            style = headingStyle(),
            color = colors.textPrimary,
            modifier = Modifier.semantics { heading() },
        )
    }
}

/** How the two sides of the switch fit beside each other. */
private enum class Fit { FULL, SMALL, STACKED }

private val SideGap = 4.dp

@Composable
private fun KindSwitch(card: FfiImportCard, open: FfiOpenSongs, modifier: Modifier, onPick: (FfiOpenKind) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val kinds = FfiOpenKind.entries.map { Triple(it, kindLabel(it, card.isRegisterOnly), open.count(it).toString()) }
    val full = type.bodySm.copy(fontWeight = FontWeight.Medium).inLinesOf(18.sp)
    val small = full.copy(fontSize = 12.sp)
    val pill = type.monoXs.copy(letterSpacing = 0.sp)
    BoxWithConstraints(modifier) {
        // The border and the air inside it, on both sides, and between the two.
        val room = maxWidth - 2.dp - SideGap * 3
        val sizes = listOf(Fit.FULL, Fit.SMALL).map { fit ->
            kinds.map { (_, label, count) ->
                val words = textWidth(label, if (fit == Fit.FULL) full else small)
                val number = when (fit) {
                    Fit.FULL -> 8.dp + maxOf(textWidth(count, pill) + 14.dp, 20.dp)
                    else -> 6.dp + textWidth(count, small.copy(fontWeight = FontWeight.SemiBold))
                }
                words + number + 16.dp
            }
        }
        val nth = sizes.indexOfFirst { (first, second) -> first + second <= room }
        val fit = if (nth < 0) Fit.STACKED else Fit.entries[nth]
        val side: @Composable (Int, Modifier) -> Unit = { place, width ->
            val (kind, label, count) = kinds[place]
            Side(
                label = label,
                count = count,
                name = "$label, $count, ${card.from}",
                isPicked = kind == open.kind,
                isSmall = fit == Fit.SMALL,
                style = if (fit == Fit.SMALL) small else full,
                pill = pill,
                modifier = width,
                onClick = { onPick(kind) },
            )
        }
        Surface(
            color = colors.surfaceLow,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.borderSubtle),
        ) {
            if (fit == Fit.STACKED) {
                Column(Modifier.fillMaxWidth().padding(vertical = 1.dp).selectableGroup()) {
                    kinds.indices.forEach { side(it, Modifier.fillMaxWidth()) }
                }
            } else {
                // Both sides are as wide, unless one needs more than half.
                val (first, second) = sizes[nth]
                val half = room / 2
                val left = if (first > half) first else if (second > half) room - second else half
                Row(Modifier.padding(horizontal = 1.dp + SideGap / 2).selectableGroup()) {
                    side(0, Modifier.width(left + SideGap))
                    side(1, Modifier.width(room - left + SideGap))
                }
            }
        }
    }
}

/** The whole height of the strip can be pressed. What is seen of a side is 5 dp smaller at the top and the bottom. */
@Composable
private fun Side(
    label: String,
    count: String,
    name: String,
    isPicked: Boolean,
    isSmall: Boolean,
    style: TextStyle,
    pill: TextStyle,
    modifier: Modifier,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    Box(
        modifier = modifier
            .heightIn(min = 50.dp)
            .selectable(selected = isPicked, role = Role.Tab, onClick = onClick)
            .semantics { contentDescription = name },
        contentAlignment = Alignment.Center,
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(if (isSmall) 6.dp else 8.dp, Alignment.CenterHorizontally),
            modifier = Modifier
                .padding(horizontal = SideGap / 2, vertical = 5.dp)
                .fillMaxWidth()
                .heightIn(min = 40.dp)
                .clip(SoulbeetShapes.sm)
                .background(if (isPicked) colors.surfaceHigh else Color.Transparent)
                .border(1.dp, if (isPicked) colors.borderDefault else Color.Transparent, SoulbeetShapes.sm),
        ) {
            Text(
                text = label,
                style = style,
                color = if (isPicked) colors.textPrimary else colors.textSecondary,
            )
            if (isSmall) {
                Text(count, style = style.copy(fontWeight = FontWeight.SemiBold), color = colors.gold)
            } else {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .heightIn(min = 20.dp)
                        .widthIn(min = 20.dp)
                        .background(colors.goldSurface, SoulbeetShapes.full)
                        .border(1.dp, colors.gold.copy(alpha = 0.35f), SoulbeetShapes.full)
                        .padding(horizontal = 7.dp),
                ) { Text(count, style = pill, color = colors.gold) }
            }
        }
    }
}

/** `2 of 3`, and the ways to the songs beside it. */
@Composable
private fun Place(open: FfiOpenSongs, margin: Dp, modifier: Modifier, onTurn: (forward: Boolean) -> Unit) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
        modifier = modifier.heightIn(min = 48.dp),
    ) {
        Text(
            text = placeText(open),
            style = placeStyle(),
            color = LocalSoulbeetColors.current.textPrimary,
            modifier = Modifier.padding(end = 12.dp),
        )
        Row {
            Arrow(open, forward = false, isLast = open.place <= 1uL, end = 13.dp) { onTurn(false) }
            // The tip of the arrow ends on the margin, its target with the card.
            Box(Modifier.reachesOver(start = 0.dp, end = margin, vertical = 0.dp)) {
                Arrow(open, forward = true, isLast = open.place >= open.total, end = margin - ChevronAir) { onTurn(true) }
            }
        }
    }
}

private val ChevronSize = 22.dp

/** What the icon leaves free at the right of its arrow. */
private val ChevronAir = 7.33.dp

@Composable
private fun Arrow(open: FfiOpenSongs, forward: Boolean, isLast: Boolean, end: Dp, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val name = stringResource(if (forward) R.string.activity_next_song else R.string.activity_previous_song)
    val waits = open.turning == forward
    // The arrow that waits for its song keeps the focus.
    val isOff = isLast || open.turning != null
    Box(
        contentAlignment = Alignment.CenterEnd,
        modifier = Modifier
            .heldAfterMoves(rememberHold())
            .size(48.dp)
            .clip(SoulbeetShapes.full)
            .clickable(role = Role.Button) { if (!isOff) onClick() }
            .semantics {
                contentDescription = name
                if (isOff) disabled()
            }
            .padding(end = end),
    ) {
        if (waits) {
            CircularProgressIndicator(Modifier.size(16.dp), color = colors.textPrimary, strokeWidth = 2.dp)
        } else {
            Icon(
                imageVector = if (forward) Icons.Outlined.ChevronRight else Icons.Outlined.ChevronLeft,
                contentDescription = null,
                tint = if (isLast) colors.textDisabled else colors.textPrimary,
                modifier = Modifier.size(ChevronSize),
            )
        }
    }
}
