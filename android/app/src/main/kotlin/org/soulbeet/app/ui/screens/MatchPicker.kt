package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.Link
import androidx.compose.material.icons.outlined.MusicNote
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.data.ImportWay
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.MatchKey
import org.soulbeet.app.data.key
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportTags
import org.soulbeet.core.FfiMatchCandidate
import org.soulbeet.core.FfiMatchKind

/** Why the matches in sight are not the newest, and whether they load again. */
internal data class MatchReload(val reason: String, val isLoading: Boolean)

/** What a picker asks for. */
internal class MatchPickerActions(
    val edit: (change: (MatchDraft) -> MatchDraft) -> Unit,
    val import: (FfiImportChoice) -> Unit,
    val loadAgain: () -> Unit,
)

/** What keeps a picker from sending an import. */
internal data class PickerLocks(
    /** One is on its way, so nothing can be changed either. */
    val busy: Boolean = false,
    /** The connection is gone. What only chooses or types something still works. */
    val heldBack: Boolean = false,
) {
    val isAny get() = busy || heldBack
}

/**
 * The matches of one kept import, the button that imports the one picked, and the other ways. The
 * same picker as on the web. It ends with the card it is in.
 */
@Composable
internal fun MatchPicker(
    draft: MatchDraft,
    locks: PickerLocks,
    isWide: Boolean,
    reload: MatchReload?,
    /** Why the last import that was asked for in here was refused. */
    refusal: String?,
    /** It was there when the list was opened. */
    isRefusalOld: Boolean,
    actions: MatchPickerActions,
    modifier: Modifier = Modifier,
) {
    val lead = draft.lead
    val isAlbum = draft.found.kind == FfiMatchKind.ALBUM
    val working = if (locks.busy) draft.workingWay else null
    val leadRefusal = refusal?.takeIf { draft.asked == lead }
    val send = { way: ImportWay -> if (!locks.isAny) draft.choice(way)?.let(actions.import) }
    // Once a long list shows whole, one of its matches lies where the line to press was.
    var grown by remember { mutableStateOf<PressPlace?>(null) }
    // The first match that came in then, for the focus of the line.
    var cameIn by remember { mutableStateOf<MatchKey?>(null) }
    Column(modifier.fillMaxWidth()) {
        PickerLine(
            text = when {
                lead == ImportWay.TAGS -> missingTagsText(draft.found.kind)
                lead != ImportWay.MATCH -> stringResource(R.string.downloads_picker_no_matches)
                isAlbum -> stringResource(R.string.downloads_picker_check_album)
                else -> stringResource(R.string.downloads_picker_check_song)
            },
            reload = reload,
            heldBack = locks.heldBack,
            isWide = isWide,
            onAgain = actions.loadAgain,
        )
        // An answer about a way that is not here any more has no button to stand at.
        if (draft.hasLostWay) {
            refusal?.let { TransferReason(it, isRefusalOld, Modifier.raised(9.dp).padding(bottom = 9.dp)) }
        }
        if (lead == ImportWay.MATCH) {
            Choices(draft, isLocked = locks.busy, isWide = isWide, takesFocus = cameIn) { key ->
                if (grown?.press() != false) {
                    grown = null
                    actions.edit { it.copy(picked = key) }
                }
            }
            val isShort = draft.shown.size < draft.found.candidates.size
            if (isShort) {
                FoldRow(
                    label = stringResource(R.string.downloads_picker_show_all, draft.found.candidates.size),
                    open = null,
                    isLocked = locks.busy,
                ) {
                    grown = PressPlace().apply { press() }
                    cameIn = draft.found.candidates.getOrNull(draft.shown.size)?.key
                    actions.edit { it.copy(showsAll = true) }
                }
            }
            ImportButton(
                word = stringResource(
                    if (isAlbum) R.string.downloads_picker_import_edition else R.string.downloads_picker_import_song,
                ),
                leads = true,
                isReady = draft.choice(lead) != null,
                locks = locks,
                isWorking = working == lead,
                isWide = isWide,
                modifier = Modifier.padding(top = if (isShort) 0.dp else if (isWide) 16.dp else 14.dp),
            ) { send(lead) }
            leadRefusal?.let { TransferReason(it, isRefusalOld, Modifier.padding(top = 10.dp)) }
        } else {
            WayForm(draft, lead, leads = true, locks, working == lead, isWide, leadRefusal, isRefusalOld, actions.edit) { send(lead) }
        }
        FoldRow(
            label = stringResource(R.string.downloads_picker_other_ways),
            open = draft.waysOpen,
            isLocked = locks.busy,
            // A reason brings air of its own.
            modifier = if (leadRefusal != null) Modifier.raised(5.dp) else Modifier,
        ) { actions.edit { it.copy(waysOpen = !it.waysOpen) } }
        if (draft.waysOpen) {
            Column(
                verticalArrangement = Arrangement.spacedBy(4.dp),
                modifier = Modifier.padding(bottom = 8.dp),
            ) {
                draft.otherWays.forEach { way ->
                    val reason = refusal?.takeIf { draft.asked == way }
                    val isOpen = way != ImportWay.SEPARATELY && draft.openWay == way
                    Column {
                        if (way == ImportWay.SEPARATELY) {
                            SeparatelyRow(locks, isWorking = working == way) { send(way) }
                        } else {
                            OpeningRow(way, isAlbum, isOpen, locks.busy) { actions.edit { it.toggleWay(way) } }
                        }
                        if (isOpen) {
                            WayForm(draft, way, leads = false, locks, working == way, isWide, reason, isRefusalOld, actions.edit) {
                                send(way)
                            }
                        } else {
                            reason?.let { TransferReason(it, isRefusalOld, Modifier.padding(start = TextLine, top = 2.dp)) }
                        }
                    }
                }
            }
        }
    }
}

/** Moves this up, and all that follows it. */
private fun Modifier.raised(by: Dp) = layout { measurable, constraints ->
    val placeable = measurable.measure(constraints)
    val up = by.roundToPx()
    layout(placeable.width, placeable.height - up) { placeable.place(0, -up) }
}

/** Where the text of a match starts, inside its box: the circle of 20 dp and 24 dp of air. */
private val TextLine = 56.dp

/** What to do, or why the matches below it are old. */
@Composable
private fun PickerLine(
    text: String,
    reload: MatchReload?,
    heldBack: Boolean,
    isWide: Boolean,
    onAgain: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isOff = heldBack || reload?.isLoading == true
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        // As high as its button needs, so nothing moves in a wide list when it comes.
        modifier = if (isWide || reload != null) Modifier.heightIn(min = 48.dp) else Modifier,
    ) {
        Text(
            text = reload?.reason ?: text,
            style = type.bodySm.inLinesOf(19.sp),
            color = if (reload != null) colors.crimsonText else colors.textSecondary,
            modifier = Modifier
                .weight(1f)
                .padding(vertical = 9.dp)
                .semantics { if (reload != null) liveRegion = LiveRegionMode.Polite },
        )
        if (reload != null) {
            Box(
                contentAlignment = Alignment.CenterEnd,
                modifier = Modifier
                    .clip(SoulbeetShapes.sm)
                    .clickable(role = Role.Button) { if (!isOff) onAgain() }
                    .semantics { if (isOff) disabled() }
                    .heightIn(min = 48.dp)
                    .widthIn(min = 48.dp)
                    .padding(start = 12.dp)
                    .alpha(if (heldBack) 0.5f else 1f),
            ) {
                Text(
                    text = stringResource(R.string.downloads_try_again),
                    style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                    color = colors.textPrimary,
                )
            }
        }
    }
}

@Composable
private fun missingTagsText(kind: FfiMatchKind): String = stringResource(
    when (kind) {
        FfiMatchKind.ALBUM -> R.string.downloads_picker_album_missing_tags
        FfiMatchKind.TRACK -> R.string.downloads_picker_track_missing_tags
    },
)

@Composable
private fun Choices(
    draft: MatchDraft,
    isLocked: Boolean,
    isWide: Boolean,
    takesFocus: MatchKey?,
    onPick: (MatchKey) -> Unit,
) {
    val group = stringResource(R.string.downloads_choose_match)
    Column(
        verticalArrangement = Arrangement.spacedBy(8.dp),
        modifier = Modifier
            .selectableGroup()
            .semantics { contentDescription = group },
    ) {
        draft.shown.forEach { candidate ->
            Choice(
                candidate = candidate,
                kind = draft.found.kind,
                source = candidate.dataSource.takeIf { draft.mixesSources },
                isPicked = candidate.key == draft.picked,
                isLocked = isLocked,
                isWide = isWide,
                takesFocus = candidate.key == takesFocus,
            ) { onPick(candidate.key) }
        }
    }
}

@Composable
private fun Choice(
    candidate: FfiMatchCandidate,
    kind: FfiMatchKind,
    source: String?,
    isPicked: Boolean,
    isLocked: Boolean,
    isWide: Boolean,
    takesFocus: Boolean,
    onPick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val focus = remember { FocusRequester() }
    if (takesFocus) LaunchedEffect(Unit) { focus.requestFocusIfPresent() }
    val ring = if (isPicked) colors.leafSolid else colors.textMuted
    Row(
        horizontalArrangement = Arrangement.spacedBy(24.dp),
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .background(colors.canvas)
            .border(1.dp, if (isPicked) colors.leafSolid else colors.borderDefault, SoulbeetShapes.sm)
            .focusRequester(focus)
            .selectable(selected = isPicked, enabled = !isLocked, role = Role.RadioButton, onClick = onPick)
            .padding(12.dp),
    ) {
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier
                .size(20.dp)
                .border(2.dp, ring, SoulbeetShapes.full),
        ) {
            if (isPicked) Box(Modifier.size(10.dp).background(colors.leafSolid, SoulbeetShapes.full))
        }
        Column(Modifier.weight(1f)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    text = candidate.title,
                    style = type.body.copy(fontWeight = FontWeight.SemiBold).inLinesOf(20.sp),
                    color = colors.textPrimary,
                    modifier = Modifier.weight(1f).alignByBaseline(),
                )
                candidate.lengthSecs?.takeIf { kind == FfiMatchKind.TRACK }?.let { seconds ->
                    Text(
                        text = "${seconds.toInt() / 60}:${(seconds.toInt() % 60).toString().padStart(2, '0')}",
                        style = type.monoSm,
                        color = colors.textSecondary,
                        modifier = Modifier.alignByBaseline(),
                    )
                }
            }
            val lines = facts(candidate, kind, source).filter { it.isNotEmpty() }
            if (isWide) FactLine(lines.flatten()) else lines.forEach { FactLine(it) }
            candidate.difference?.let {
                Text(text = it, style = type.bodySm.inLinesOf(19.5.sp), color = colors.gold)
            }
        }
    }
}

/** What is known of a match, on the two lines it takes in a narrow list. */
@Composable
private fun facts(candidate: FfiMatchCandidate, kind: FfiMatchKind, source: String?): List<List<String>> {
    fun known(text: String?) = text?.trim()?.ifEmpty { null }
    val year = candidate.year?.toString()
    val country = known(candidate.country)
    val version = known(candidate.disambig)
    return when (kind) {
        FfiMatchKind.ALBUM -> listOf(
            listOfNotNull(known(candidate.artist), year, country, source),
            listOfNotNull(
                version,
                candidate.tracks?.let {
                    pluralStringResource(
                        R.plurals.downloads_picker_matched_of,
                        it.total.toInt(),
                        it.total.toInt(),
                        it.matched.toInt(),
                    )
                },
                candidate.tracks?.extraFiles?.toInt()?.takeIf { it > 0 }?.let {
                    pluralStringResource(R.plurals.downloads_picker_left_behind, it, it)
                },
            ),
        )
        FfiMatchKind.TRACK -> listOf(
            listOfNotNull(known(candidate.artist), known(candidate.album)),
            listOfNotNull(year, country, source, version),
        )
    }
}

/** A part that does not fit goes to the next line as a whole. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FactLine(parts: List<String>) {
    val style = LocalSoulbeetTypography.current.bodySm.inLinesOf(19.5.sp)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        parts.forEachIndexed { nth, part ->
            Text(
                text = if (nth < parts.lastIndex) "$part\u00a0·" else part,
                style = style,
                color = LocalSoulbeetColors.current.textSecondary,
            )
        }
    }
}

/** A line that unfolds what is below it. [open] is null for one that goes once it was pressed. */
@Composable
private fun FoldRow(
    label: String,
    open: Boolean?,
    isLocked: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        modifier = modifier
            .fillMaxWidth()
            .opens(open, isLocked, onClick)
            .heightIn(min = 48.dp),
    ) {
        Text(
            text = label,
            style = LocalSoulbeetTypography.current.body.copy(fontSize = 14.sp, lineHeight = 20.sp),
            color = colors.textSecondary,
            modifier = Modifier.weight(1f),
        )
        Arrow(open == true)
    }
}

/** The arrow, not its icon, ends on the margin. */
@Composable
private fun Arrow(isUp: Boolean) {
    Icon(
        imageVector = if (isUp) Icons.Filled.KeyboardArrowUp else Icons.Filled.KeyboardArrowDown,
        contentDescription = null,
        tint = LocalSoulbeetColors.current.textSecondary,
        modifier = Modifier.offset(x = 5.dp).size(20.dp),
    )
}

/** It stays reachable, and says that it cannot be used, while [isLocked]. */
private fun Modifier.opens(open: Boolean?, isLocked: Boolean, onClick: () -> Unit) = this
    .clip(SoulbeetShapes.sm)
    .clickable(role = Role.Button) { if (!isLocked) onClick() }
    .semantics {
        if (isLocked) disabled()
        when (open) {
            true -> collapse { if (!isLocked) onClick(); true }
            false -> expand { if (!isLocked) onClick(); true }
            null -> {}
        }
    }

@Composable
private fun OpeningRow(way: ImportWay, isAlbum: Boolean, isOpen: Boolean, isLocked: Boolean, onClick: () -> Unit) {
    val (icon, name, hint) = when (way) {
        ImportWay.TAGS -> Triple(
            Icons.Outlined.Edit,
            R.string.downloads_picker_edit_tags,
            if (isAlbum) R.string.downloads_picker_edit_tags_hint else R.string.downloads_picker_edit_tags_hint_song,
        )
        else -> Triple(
            Icons.Outlined.Link,
            R.string.downloads_picker_use_link,
            if (isAlbum) R.string.downloads_picker_use_link_hint else R.string.downloads_picker_use_link_hint_song,
        )
    }
    WayRow(icon, stringResource(hint), Modifier.opens(isOpen, isLocked, onClick), end = { Arrow(isOpen) }) { style ->
        Text(stringResource(name), style = style)
    }
}

@Composable
private fun SeparatelyRow(locks: PickerLocks, isWorking: Boolean, onClick: () -> Unit) {
    val name = stringResource(R.string.downloads_picker_import_singletons)
    val importing = stringResource(R.string.downloads_importing)
    WayRow(
        icon = Icons.Outlined.MusicNote,
        hint = stringResource(R.string.downloads_picker_import_singletons_hint),
        modifier = Modifier
            .heldAfterMoves(rememberHold())
            .opens(null, locks.isAny, onClick)
            .alpha(if (locks.heldBack && !isWorking) 0.5f else 1f),
    ) { style ->
        ChangingWords(
            words = listOf(name),
            showing = if (isWorking) importing else name,
            working = importing,
            style = style,
            contentAlignment = Alignment.CenterStart,
        )
    }
}

@Composable
private fun WayRow(
    icon: ImageVector,
    hint: String,
    modifier: Modifier,
    end: @Composable () -> Unit = {},
    name: @Composable (TextStyle) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(24.dp),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .padding(start = 12.dp, top = 5.5.dp, bottom = 5.5.dp),
    ) {
        Icon(icon, contentDescription = null, tint = colors.textSecondary, modifier = Modifier.size(20.dp))
        Column(Modifier.weight(1f)) {
            name(type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, color = colors.textPrimary))
            Text(hint, style = type.bodySm.copy(fontSize = 12.sp, lineHeight = 17.sp), color = colors.textSecondary)
        }
        end()
    }
}

/** The field or the fields of a way, with the button that imports it. */
@Composable
private fun WayForm(
    draft: MatchDraft,
    way: ImportWay,
    /** The picker is about this way, so its button is the one that stands out. */
    leads: Boolean,
    locks: PickerLocks,
    isWorking: Boolean,
    isWide: Boolean,
    refusal: String?,
    isRefusalOld: Boolean,
    edit: ((MatchDraft) -> MatchDraft) -> Unit,
    onImport: () -> Unit,
) {
    // The key of the keyboard goes to what is missing before it imports.
    val missing = remember { FocusRequester() }
    val onDone = { if (draft.choice(way) == null) missing.requestFocusIfPresent() else false.also { onImport() } }
    Column(if (leads) Modifier else Modifier.padding(top = 4.dp, bottom = 12.dp)) {
        if (way == ImportWay.TAGS && !leads && draft.found.missingTags) {
            Text(
                text = missingTagsText(draft.found.kind),
                style = LocalSoulbeetTypography.current.bodySm.inLinesOf(19.sp),
                color = LocalSoulbeetColors.current.textSecondary,
                modifier = Modifier.padding(bottom = 12.dp),
            )
        }
        if (way == ImportWay.TAGS) {
            TagFields(draft.tags, draft.found.kind, locks.busy, isWide, missing, onDone) { tags ->
                edit { it.copy(tags = tags) }
            }
        } else {
            Field(
                label = when (draft.found.kind) {
                    FfiMatchKind.ALBUM -> R.string.downloads_picker_mb_release
                    FfiMatchKind.TRACK -> R.string.downloads_picker_mb_recording
                },
                value = draft.link,
                isLocked = locks.busy,
                keyboard = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                onDone = onDone,
                modifier = Modifier.focusRequester(missing),
            ) { link -> edit { it.copy(link = link) } }
        }
        ImportButton(
            word = stringResource(
                if (way == ImportWay.TAGS) R.string.downloads_picker_tag_import else R.string.downloads_picker_link_import,
            ),
            leads = leads,
            isReady = draft.choice(way) != null,
            locks = locks,
            isWorking = isWorking,
            isWide = isWide,
            modifier = Modifier.padding(top = if (!leads) 12.dp else if (isWide) 16.dp else 14.dp),
            onClick = onImport,
        )
        refusal?.let { TransferReason(it, isRefusalOld, Modifier.padding(top = 10.dp)) }
    }
}

@Composable
private fun TagFields(
    tags: FfiImportTags,
    kind: FfiMatchKind,
    isLocked: Boolean,
    isWide: Boolean,
    /** Goes to the first field that needs something and is empty. */
    missing: FocusRequester,
    onDone: () -> Boolean,
    onChange: (FfiImportTags) -> Unit,
) {
    val isAlbum = kind == FfiMatchKind.ALBUM
    // The two that need something come first.
    val empty = listOf(tags.artist, if (isAlbum) tags.album.orEmpty() else tags.title).indexOfFirst { it.isBlank() }
    val names = KeyboardOptions(capitalization = KeyboardCapitalization.Words, imeAction = ImeAction.Next)
    val fields = listOfNotNull<@Composable (Modifier) -> Unit>(
        { width ->
            val label = if (isAlbum) R.string.downloads_picker_artist_album_artist_req else R.string.downloads_picker_artist_req
            Field(label, tags.artist, isLocked, names, onDone, width) { onChange(tags.copy(artist = it)) }
        },
        if (isAlbum) null else { width ->
            Field(R.string.downloads_picker_title_req, tags.title, isLocked, names, onDone, width) {
                onChange(tags.copy(title = it))
            }
        },
        { width ->
            val label = if (isAlbum) R.string.downloads_picker_album_title_req else R.string.downloads_picker_album_opt
            Field(label, tags.album.orEmpty(), isLocked, names, onDone, width) { onChange(tags.copy(album = it)) }
        },
        { width ->
            val digits = KeyboardOptions(keyboardType = KeyboardType.Number, imeAction = ImeAction.Done)
            Field(R.string.downloads_picker_year_opt, tags.year.orEmpty(), isLocked, digits, onDone, width) {
                onChange(tags.copy(year = it))
            }
        },
    )
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        fields.withIndex().chunked(if (isWide) 2 else 1).forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                row.forEach { (nth, field) ->
                    field(Modifier.weight(1f).then(if (nth == empty) Modifier.focusRequester(missing) else Modifier))
                }
                if (isWide && row.size == 1) Spacer(Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun Field(
    label: Int,
    value: String,
    isLocked: Boolean,
    keyboard: KeyboardOptions,
    /** Whether the focus went to another field. */
    onDone: () -> Boolean,
    modifier: Modifier = Modifier,
    onChange: (String) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val name = stringResource(label)
    var isFocused by remember { mutableStateOf(false) }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        // The field says its name itself.
        Text(
            text = name,
            style = type.bodySm.inLinesOf(19.sp),
            color = colors.textSecondary,
            modifier = Modifier.clearAndSetSemantics {},
        )
        BasicTextField(
            value = value,
            onValueChange = onChange,
            readOnly = isLocked,
            singleLine = true,
            textStyle = type.body.copy(fontWeight = FontWeight.Normal, color = colors.textPrimary),
            cursorBrush = SolidColor(colors.leafSolid),
            keyboardOptions = keyboard,
            keyboardActions = KeyboardActions(onDone = { if (!onDone()) defaultKeyboardAction(ImeAction.Done) }),
            modifier = Modifier
                .fillMaxWidth()
                .onFocusChanged { isFocused = it.isFocused }
                .semantics { contentDescription = name },
            decorationBox = { field ->
                Box(
                    contentAlignment = Alignment.CenterStart,
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .background(colors.canvas, SoulbeetShapes.sm)
                        .border(1.dp, if (isFocused) colors.leafSolid else colors.borderDefault, SoulbeetShapes.sm)
                        .padding(horizontal = 12.dp),
                ) { field() }
            },
        )
    }
}

/** Imports what one way holds. It says so itself while it does, and never changes its size. */
@Composable
private fun ImportButton(
    word: String,
    /** The one that stands out. */
    leads: Boolean,
    /** Whether everything it needs is chosen or typed. */
    isReady: Boolean,
    locks: PickerLocks,
    isWorking: Boolean,
    isWide: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val importing = stringResource(R.string.downloads_importing)
    val isStrong = isReady || isWorking
    val isGold = isStrong && leads
    val isOff = locks.isAny || !isReady
    Button(
        // It can be reached before it can be used, and keeps its colours while it works.
        onClick = { if (!isOff) onClick() },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(
            containerColor = if (isGold) colors.gold else colors.surfaceHigh,
            contentColor = when {
                isGold -> colors.sunken
                isStrong -> colors.textPrimary
                else -> colors.textMuted
            },
        ),
        border = if (isStrong && !leads) BorderStroke(1.dp, colors.borderDefault) else null,
        contentPadding = PaddingValues(horizontal = 20.dp, vertical = 8.dp),
        modifier = modifier
            .heldAfterMoves(rememberHold())
            .then(if (isWide) Modifier.widthIn(min = 200.dp) else Modifier.fillMaxWidth())
            .heightIn(min = 48.dp)
            // What is not ready yet looks like it already.
            .alpha(if (locks.heldBack && isReady && !isWorking) 0.5f else 1f)
            .semantics { if (isOff) disabled() },
    ) {
        ChangingWords(
            words = listOf(word),
            showing = if (isWorking) importing else word,
            working = importing,
            style = LocalSoulbeetTypography.current.body
                .copy(fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center),
        )
    }
}
