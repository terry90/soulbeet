package org.soulbeet.app.ui.screens

import androidx.activity.compose.BackHandler
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.MusicNote
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.soulbeet.app.DirectSearchUi
import org.soulbeet.app.R
import org.soulbeet.app.SourcePickUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.ui.components.NoticeCard
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDirectService

/** From here on the button of the field has words. */
private val WideField = 368.dp

internal class DirectSearchActions(
    val onWords: (String) -> Unit,
    val onClear: () -> Unit,
    val onSearch: () -> Unit,
    val onScope: (FfiDirectScope) -> Unit,
    val onService: (String) -> Unit,
    val onViewTransfers: () -> Unit,
    val onBack: () -> Unit,
)

/** Looks for files by a text in the services, without the catalog. Shares its words with Search. */
@Composable
internal fun DirectSearchPage(
    direct: DirectSearchUi,
    words: String,
    /** What was found, or null before anything was searched for. */
    shown: SourcePickUi?,
    /** Why nothing can be searched for or sent now. */
    @StringRes held: Int?,
    /** The listener can switch services on. */
    isAdmin: Boolean,
    actions: DirectSearchActions,
    /** How far the player and the tabs stand in front of the page. */
    pageEnd: Dp,
    /** Nothing else is open in front of it. */
    takesBack: Boolean,
    onBarHeight: (Dp) -> Unit,
) {
    BackHandler(enabled = takesBack, onBack = actions.onBack)
    val title = remember { FocusRequester() }
    val field = remember { FocusRequester() }
    var isNew by rememberSaveable { mutableStateOf(true) }
    LaunchedEffect(Unit) {
        if (!isNew) return@LaunchedEffect
        // They are there once the page is laid out.
        withFrameNanos {}
        (if (words.isBlank()) field else title).requestFocusIfPresent()
        isNew = false
    }
    val frame = PickFrame(
        title = R.string.search_direct_search,
        side = 16.dp,
        pageEnd = pageEnd,
        titleFocus = title,
        takesBack = takesBack,
        controls = {
            Controls(direct, words, isSearching = shown?.view?.searching == true, field = field, actions = actions)
        },
        idle = {
            if (direct.isSettled) {
                NoticeCard(
                    title = stringResource(R.string.search_direct_empty_title),
                    detail = stringResource(R.string.search_direct_empty_body),
                )
            }
        },
        onBarHeight = onBarHeight,
        isAdmin = isAdmin,
    )
    PickPage(shown.takeIf { direct.isSettled }, frame, held, actions.onViewTransfers, actions.onBack)
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Controls(
    direct: DirectSearchUi,
    words: String,
    isSearching: Boolean,
    field: FocusRequester,
    actions: DirectSearchActions,
) {
    val colors = LocalSoulbeetColors.current
    val services = direct.services.orEmpty()
    Column(
        verticalArrangement = Arrangement.spacedBy(12.dp),
        modifier = Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 20.dp),
    ) {
        Field(words, isSearching, field, actions)
        Scopes(direct.scope, actions.onScope)
        if (services.isNotEmpty()) {
            val group = stringResource(R.string.search_direct_sources_aria)
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.semantics { contentDescription = group },
            ) {
                services.forEach { ServiceBox(it, direct.isTicked(it), onToggle = { actions.onService(it.id) }) }
            }
        }
        if (services.any { it.isSlow }) {
            Text(stringResource(R.string.search_dc_rate_note), style = pickText(12, 18f), color = colors.textMuted)
        }
        if (direct.hasNoneTicked) {
            Text(
                text = stringResource(R.string.search_select_one_source),
                style = pickText(13, 20f),
                color = colors.crimsonText,
                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Assertive },
            )
        }
    }
}

@Composable
private fun Field(words: String, isSearching: Boolean, focus: FocusRequester, actions: DirectSearchActions) {
    val colors = LocalSoulbeetColors.current
    val focusManager = LocalFocusManager.current
    var hasFocus by remember { mutableStateOf(false) }
    val name = stringResource(R.string.search_direct_input_aria)
    val button = stringResource(R.string.search_sources_btn)
    val busy = stringResource(R.string.android_common_loading)
    val buttonStyle = pickText(14, 20f, FontWeight.SemiBold)
    val search = {
        focusManager.clearFocus()
        actions.onSearch()
    }
    BoxWithConstraints {
        val hasWords = maxWidth >= WideField && measured(button, buttonStyle) + 28.dp <= maxWidth * 0.45f
        val textStyle = pickText(15, 20f).copy(color = colors.textPrimary)
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .background(colors.surface, FieldShape)
                .border(1.dp, if (hasFocus) colors.leafSolid else colors.borderDefault, FieldShape),
        ) {
            // The same margin as in the field of Search.
            if (hasWords) {
                Icon(
                    imageVector = Icons.Outlined.Search,
                    contentDescription = null,
                    tint = colors.textMuted,
                    modifier = Modifier.padding(start = 12.dp, end = 10.dp).size(20.dp),
                )
            } else {
                Spacer(Modifier.width(12.dp))
            }
            BasicTextField(
                value = words,
                onValueChange = actions.onWords,
                singleLine = true,
                textStyle = textStyle,
                cursorBrush = SolidColor(colors.leafSolid),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { search() }),
                modifier = Modifier
                    .weight(1f)
                    .focusRequester(focus)
                    .onFocusChanged { hasFocus = it.isFocused }
                    .semantics { contentDescription = name },
                decorationBox = { input ->
                    Box(Modifier.heightIn(min = 48.dp), contentAlignment = Alignment.CenterStart) {
                        if (words.isEmpty()) {
                            Text(
                                text = stringResource(R.string.search_placeholder_direct),
                                style = textStyle,
                                color = colors.textMuted,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.clearAndSetSemantics {},
                            )
                        }
                        input()
                    }
                },
            )
            if (words.isNotEmpty()) {
                IconButton(
                    onClick = {
                        actions.onClear()
                        focus.requestFocusIfPresent()
                    },
                    modifier = Modifier.size(48.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Close,
                        contentDescription = stringResource(R.string.search_clear_search),
                        tint = colors.textMuted,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }
            Box(
                propagateMinConstraints = true,
                modifier = Modifier
                    .clip(FieldShape)
                    .clickable(role = Role.Button, onClick = search)
                    .heightIn(min = 48.dp)
                    .padding(4.dp)
                    .background(colors.leafSolid, HalfShape)
                    .semantics {
                        contentDescription = button
                        if (isSearching) stateDescription = busy
                    },
            ) {
                Box(Modifier.widthIn(min = 40.dp).heightIn(min = 40.dp), contentAlignment = Alignment.Center) {
                    // Its words keep their room, so that the field stays as wide as it is.
                    if (hasWords) {
                        Text(
                            text = button,
                            style = buttonStyle,
                            color = colors.leafInk,
                            softWrap = false,
                            modifier = Modifier
                                .padding(horizontal = 14.dp)
                                .alpha(if (isSearching) 0f else 1f)
                                .clearAndSetSemantics {},
                        )
                    }
                    if (isSearching) {
                        CircularProgressIndicator(Modifier.size(18.dp), colors.leafInk, strokeWidth = 2.dp)
                    } else if (!hasWords) {
                        Icon(
                            imageVector = Icons.Outlined.Search,
                            contentDescription = null,
                            tint = colors.leafInk,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun Scopes(chosen: FfiDirectScope, onChoose: (FfiDirectScope) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val group = stringResource(R.string.search_direct_scope_aria)
    val track = Modifier
        .fillMaxWidth()
        .background(colors.sunken, FieldShape)
        .border(1.dp, colors.borderSubtle, FieldShape)
        .selectableGroup()
        .semantics { contentDescription = group }
    val scopes = @Composable { modifier: Modifier ->
        Scope(Icons.Outlined.Folder, R.string.search_scope_folders, chosen == FfiDirectScope.FOLDERS, modifier) {
            onChoose(FfiDirectScope.FOLDERS)
        }
        Scope(Icons.Outlined.MusicNote, R.string.search_scope_files, chosen == FfiDirectScope.FILES, modifier) {
            onChoose(FfiDirectScope.FILES)
        }
    }
    // The longest word of all languages takes 71 sp, and 130 dp of the page are margins and pictures.
    val fitsInHalf = LocalConfiguration.current.screenWidthDp >= 130 + 2 * 71 * LocalDensity.current.fontScale
    if (fitsInHalf) {
        Row(track.height(IntrinsicSize.Min)) { scopes(Modifier.weight(1f).fillMaxHeight()) }
    } else {
        Column(track) { scopes(Modifier.fillMaxWidth()) }
    }
}

@Composable
private fun Scope(
    icon: ImageVector,
    @StringRes word: Int,
    isChosen: Boolean,
    modifier: Modifier,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val color = if (isChosen) colors.textPrimary else colors.textSecondary
    val look = if (isChosen) {
        Modifier.background(colors.surfaceHighest, HalfShape).border(1.dp, colors.borderDefault, HalfShape)
    } else {
        Modifier
    }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        modifier = modifier
            .clip(FieldShape)
            .selectable(isChosen, role = Role.RadioButton, onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(4.dp)
            .then(look)
            .padding(horizontal = 8.dp),
    ) {
        Icon(icon, contentDescription = null, tint = color, modifier = Modifier.size(16.dp))
        Text(stringResource(word), Modifier.weight(1f, fill = false), color, style = pickText(14, 18f, FontWeight.Medium))
    }
}

@Composable
private fun ServiceBox(service: FfiDirectService, isTicked: Boolean, onToggle: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Surface(
        shape = RoundedCornerShape(10.dp),
        color = colors.surfaceLow,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier
                .toggleable(isTicked, role = Role.Checkbox, onValueChange = { onToggle() })
                .heightIn(min = 48.dp)
                .padding(horizontal = 12.dp),
        ) {
            TickBox(if (isTicked) ToggleableState.On else ToggleableState.Off, isLocked = false)
            Text(
                text = service.name,
                style = pickText(14, 20f, FontWeight.Medium),
                color = if (isTicked) colors.textPrimary else colors.textSecondary,
            )
        }
    }
}

private val FieldShape = RoundedCornerShape(12.dp)
private val HalfShape = RoundedCornerShape(8.dp)
