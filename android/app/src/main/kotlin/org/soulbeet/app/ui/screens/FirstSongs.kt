package org.soulbeet.app.ui.screens

import android.content.res.Configuration
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.filled.QueueMusic
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerEventType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withLink
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.LifecycleResumeEffect
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.FirstSongsSettings
import org.soulbeet.app.LibrarySongs
import org.soulbeet.app.R
import org.soulbeet.app.data.listFreshness
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.librarySongs
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.rememberIsReducedMotionEnabled
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.components.tabIcon
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiNavidromeLink
import org.soulbeet.media.R as MediaR

/** What a listener can do in the guide. */
class FirstSongsActions(
    val changeLink: (String) -> Unit,
    val preview: () -> Unit,
    val findSong: () -> Unit,
    val viewActivity: () -> Unit,
    val openSettings: (FirstSongsSettings) -> Unit,
    val retry: () -> Unit,
    val goOnline: () -> Unit,
    val openLibrary: () -> Unit,
    /** The guide came back in front of the listener. */
    val check: () -> Unit,
    /** Whether the guide is on Home, as it was last drawn. */
    val stands: (Boolean) -> Unit,
)

/** How long the guide counts as in use after the last touch. */
private const val IN_USE_MS = 1_500L

/** How long an import may take to bring the songs back before the guide has the place again. */
private const val SETTLE_MS = 3_000L

/**
 * One rule for when the guide may leave, the same as in `hold.rs` of the website and the desktop
 * app. Whether it is in use is asked of what is in it now: the focus while something can be typed,
 * a touch a moment ago, a link in its field. Then it stays, whatever the library does.
 */
@Stable
internal class GuideHold {
    var touches by mutableIntStateOf(0)
        private set
    private var touched by mutableStateOf(false)
    var hasFocus by mutableStateOf(false)
        private set
    /** An import emptied the field and took the focus out of it. */
    var importTookFocus by mutableStateOf(false)
    /** The guide left with the focus, which goes to what has its place. */
    var handsFocusOn by mutableStateOf(false)

    fun touch() {
        importTookFocus = false
        touched = true
        touches++
    }

    fun focus(inside: Boolean) {
        hasFocus = inside
    }

    fun isInUse(link: String, typing: Boolean): Boolean = touched || (hasFocus && typing) || link.isNotBlank()

    @Composable
    fun Expire() {
        LaunchedEffect(touches) {
            delay(IN_USE_MS)
            touched = false
        }
    }
}

/** Compose leaves the focus in a field after the keyboard is gone. */
@Composable
private fun canType(): Boolean {
    val keyboard = WindowInsets.ime
    val density = LocalDensity.current
    val shown by remember(keyboard, density) { derivedStateOf { keyboard.getBottom(density) > 0 } }
    val device = LocalConfiguration.current
    return shown || (
        device.keyboard != Configuration.KEYBOARD_NOKEYS &&
            device.hardKeyboardHidden != Configuration.HARDKEYBOARDHIDDEN_YES
        )
}

/** As a browser does: a press beside the guide takes the focus out of it, while its field is empty. */
@Composable
internal fun Modifier.leavesEmptyField(hold: GuideHold, link: String): Modifier {
    val focus = LocalFocusManager.current
    val empty by rememberUpdatedState(link.isBlank())
    return pointerInput(hold) {
        awaitPointerEventScope {
            while (true) {
                // The guide counts its touches between these two passes.
                awaitPointerEvent(PointerEventPass.Initial)
                val before = hold.touches
                val event = awaitPointerEvent(PointerEventPass.Main)
                if (event.type == PointerEventType.Press && hold.touches == before) {
                    hold.importTookFocus = false
                    if (hold.hasFocus && empty) focus.clearFocus()
                }
            }
        }
    }
}

private val CardInside = 14.dp

/** The record of the guide on the website and in the desktop app. */
private val Record: ImageVector = ImageVector.Builder("Soulbeet.Record", 24.dp, 24.dp, 36f, 36f).run {
    fun ring(radius: Float, width: Float, alpha: Float) = addPath(
        addPathNodes("M${18 - radius} 18a$radius $radius 0 1 1 ${radius * 2} 0a$radius $radius 0 1 1 ${-radius * 2} 0Z"),
        stroke = SolidColor(Color.Black),
        strokeLineWidth = width,
        strokeAlpha = alpha,
    )
    ring(15.5f, 1.5f, 0.9f)
    ring(11.5f, 1.1f, 0.42f)
    ring(7.5f, 1.1f, 0.28f)
    addPath(
        addPathNodes("M18 6.5A11.5 11.5 0 0 1 28.5 13.5"),
        stroke = SolidColor(Color.Black),
        strokeLineWidth = 1.8f,
        strokeLineCap = StrokeCap.Round,
    )
    addPath(addPathNodes("M14.8 18a3.2 3.2 0 1 1 6.4 0a3.2 3.2 0 1 1 -6.4 0Z"), fill = SolidColor(Color.Black))
    build()
}

/** What stands at the top of Home until there is something to show. */
internal enum class HomeStart { WAITING, GUIDE, NOTHING_PLAYED }

private const val PATIENCE_MS = 500L

@Composable
internal fun homeStart(state: AppUiState, hasShelves: Boolean, hold: GuideHold, onStands: (Boolean) -> Unit): HomeStart? {
    val songs = state.librarySongs
    val stood = state.firstSongsStood
    var drawn by remember { mutableStateOf(false) }
    // The guide has not been on the page since there was music.
    var hadMusic by remember { mutableStateOf(false) }
    hold.Expire()
    // A library that opens at once shows no grey bars first.
    val slow by produceState(false, songs) {
        value = false
        if (songs == LibrarySongs.UNASKED) {
            delay(PATIENCE_MS)
            value = true
        }
    }
    val settling = hadMusic && !stood && songs == LibrarySongs.NONE &&
        (state.activeTransfersCount > 0 || state.isFolderArriving)
    LaunchedEffect(settling) {
        if (settling) {
            delay(SETTLE_MS)
            hadMusic = false
        }
    }
    val typing = canType()
    val stands = (songs == LibrarySongs.NONE && !settling) || (stood && hold.isInUse(state.firstSongsLink, typing))
    val start = when {
        // Nothing in the guide works in Offline Only. It comes back with what was typed in it.
        stands && !state.config.offlineOnly -> HomeStart.GUIDE
        settling -> HomeStart.WAITING
        hasShelves -> null
        songs == LibrarySongs.UNASKED -> HomeStart.WAITING.takeIf { slow }
        songs == LibrarySongs.SOME -> HomeStart.NOTHING_PLAYED
        else -> HomeStart.WAITING
    }
    val leavesWithFocus = drawn && start != HomeStart.GUIDE && (hold.hasFocus || hold.importTookFocus)
    SideEffect {
        drawn = start == HomeStart.GUIDE
        if (leavesWithFocus) hold.handsFocusOn = true
        if (drawn) hold.handsFocusOn = false
        if (stands != stood) onStands(stands)
        if (songs == LibrarySongs.SOME) hadMusic = true else if (start == HomeStart.GUIDE) hadMusic = false
    }
    return start
}

/** Longer text than any link would weigh on the saved state of the whole app. */
private const val LONGEST_KEPT_LINK = 2_000

/**
 * Android may end the app while the listener is in the browser. The typed link is there again
 * afterwards, for the account it was typed in, and so is the guide if it stood.
 */
@Composable
internal fun KeepsTypedLink(state: AppUiState, changeLink: (String) -> Unit, stands: (Boolean) -> Unit) {
    var kept by rememberSaveable { mutableStateOf("") }
    var keptFor by rememberSaveable { mutableStateOf("") }
    var keptStood by rememberSaveable { mutableStateOf(false) }
    var restored by remember { mutableStateOf(false) }
    val account = "${state.config.serverUrl} ${state.config.username}"
    val typed = state.firstSongsLink
    val stood = state.firstSongsStood
    LaunchedEffect(account, typed, stood) {
        val isBack = !restored && typed.isEmpty() && kept.isNotEmpty() && keptFor == account
        restored = true
        if (isBack) {
            changeLink(kept)
            if (keptStood) stands(true)
        } else {
            kept = typed.takeIf { it.length <= LONGEST_KEPT_LINK }.orEmpty()
            keptFor = account
            keptStood = stood
        }
    }
}

@Composable
internal fun StartOfHome(
    start: HomeStart,
    state: AppUiState,
    actions: FirstSongsActions,
    hold: GuideHold,
    pageEnd: Dp,
    landing: Modifier,
) {
    when (start) {
        HomeStart.WAITING -> FirstSongsWaiting(state, actions, landing)
        HomeStart.GUIDE -> FirstSongsGuide(state, actions, pageEnd, hold)
        HomeStart.NOTHING_PLAYED -> Column(landing) {
            WayRow(AppTab.LIBRARY.tabIcon(), stringResource(R.string.home_open_library), actions.openLibrary)
            WayRow(AppTab.SEARCH.tabIcon(), stringResource(R.string.home_onboarding_find_song), actions.findSong)
        }
    }
}

/** The guide while the library has no songs yet. */
@Composable
private fun FirstSongsGuide(state: AppUiState, actions: FirstSongsActions, pageEnd: Dp, hold: GuideHold) {
    val arriving = state.activeTransfersCount
    val colors = LocalSoulbeetColors.current
    LifecycleResumeEffect(state.config.isConfigured) {
        actions.check()
        onPauseOrDispose {}
    }
    DisposableEffect(hold) { onDispose { hold.focus(false) } }
    Column(
        modifier = Modifier
            .onFocusChanged { hold.focus(it.hasFocus) }
            .pointerInput(hold) {
                awaitPointerEventScope {
                    while (true) {
                        awaitPointerEvent(PointerEventPass.Initial)
                        hold.touch()
                    }
                }
            },
    ) {
        TitleRow(arriving, state.isFolderArriving, actions.viewActivity, isOld = state.listFreshness in Reconnecting) {
            Icon(Record, contentDescription = null, tint = colors.leafText, modifier = Modifier.size(24.dp))
            Text(
                text = stringResource(R.string.home_onboarding_first_songs),
                style = LocalSoulbeetTypography.current.titleLg,
                color = colors.textPrimary,
                modifier = Modifier.semantics { heading() },
            )
        }
        Spacer(Modifier.height(12.dp))
        GuideCard {
            PlaylistLink(state, actions, pageEnd, hold)
        }
        Spacer(Modifier.height(12.dp))
        WayRow(AppTab.SEARCH.tabIcon(), stringResource(R.string.home_onboarding_find_song), actions.findSong)
    }
}

/**
 * Stands where the guide will, while nobody knows yet whether there are songs: grey bars, or the
 * reason and a button.
 */
@Composable
private fun FirstSongsWaiting(state: AppUiState, actions: FirstSongsActions, landing: Modifier) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val songs = state.librarySongs
    val offline = songs == LibrarySongs.OFFLINE_ONLY
    val reading = !offline && songs != LibrarySongs.UNREAD
    val label = stringResource(R.string.android_home_syncing_library)
    val pulse = if (reading) breathing() else 1f
    Column(if (reading) landing.clearAndSetSemantics { contentDescription = label } else Modifier) {
        TitleRow(arriving = 0, isFolder = false, onViewActivity = {}) {
            Box(Modifier.size(24.dp).alpha(pulse).clip(SoulbeetShapes.full).background(colors.surfaceHighest))
            Box(Modifier.alpha(pulse)) { GreyWords(stringResource(R.string.home_onboarding_first_songs), type.titleLg) }
        }
        Spacer(Modifier.height(12.dp))
        GuideCard {
            Column(Modifier.alpha(pulse)) {
                GreyWords(stringResource(R.string.home_onboarding_tab_playlist_title), type.titleMd)
                Spacer(Modifier.height(4.dp))
                GreyWords(stringResource(R.string.home_onboarding_playlist_sentence), type.bodySm)
                Spacer(Modifier.height(16.dp))
                GreyWords(stringResource(R.string.home_onboarding_playlist_link), type.bodySm)
                Spacer(Modifier.height(4.dp))
                Box(
                    Modifier
                        .fillMaxWidth()
                        .height(48.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(colors.sunken)
                        .border(1.dp, colors.borderSubtle, RoundedCornerShape(8.dp)),
                )
            }
            Spacer(Modifier.height(8.dp))
            if (reading) {
                Box(
                    Modifier.fillMaxWidth().height(48.dp).alpha(pulse).clip(SoulbeetShapes.full).background(colors.surfaceHighest),
                )
            } else {
                MainPill(
                    text = stringResource(if (offline) MediaR.string.player_go_online else MediaR.string.errors_retry),
                    icon = if (offline) Icons.Outlined.CloudOff else Icons.Outlined.Refresh,
                    onClick = if (offline) actions.goOnline else actions.retry,
                )
            }
            Spacer(Modifier.height(12.dp))
            Box {
                Column(Modifier.alpha(if (reading) pulse else 0f)) {
                    Box {
                        GreyWords(stringResource(R.string.home_onboarding_playlist_services), type.bodySm)
                        KeepsRoom(stringResource(R.string.home_onboarding_playlist_empty_url_hint))
                        KeepsRoom("${folderNotice(state)} ${stringResource(R.string.home_onboarding_open_settings)}")
                    }
                    Spacer(Modifier.height(4.dp))
                    GreyWords(stringResource(R.string.home_onboarding_playlist_limits), type.bodySm)
                }
                if (!reading) {
                    Text(
                        text = stringResource(if (offline) R.string.home_onboarding_unread_offline else R.string.home_onboarding_unread),
                        style = type.bodySm,
                        color = colors.textSecondary,
                        modifier = landing.semantics { liveRegion = LiveRegionMode.Polite },
                    )
                }
            }
        }
    }
}

/** The ways to get songs, below a list of the library that has none. */
@Composable
internal fun WaysToStart(onImportPlaylist: () -> Unit, onFindSong: () -> Unit, modifier: Modifier = Modifier) {
    Column(modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        MainPill(
            stringResource(R.string.home_onboarding_tab_playlist_title),
            onClick = onImportPlaylist,
            icon = Icons.AutoMirrored.Filled.QueueMusic,
        )
        val colors = LocalSoulbeetColors.current
        Pill(colors.surfaceHigh, colors.textPrimary, onFindSong, BorderStroke(1.dp, colors.borderDefault)) {
            ChangingWords(emptyList(), stringResource(R.string.home_onboarding_find_song), style = pillText(), icon = AppTab.SEARCH.tabIcon())
        }
    }
}

/** Songs on their way as they look at their longest. */
private const val MANY = 88

private val Reconnecting = setOf(FfiFreshness.STALE, FfiFreshness.UNANSWERED)

/**
 * The title of the guide, or what is on its way. Both lines are always there and one is hidden, so
 * that nothing below moves when songs arrive.
 */
@Composable
private fun TitleRow(
    arriving: Int,
    /** A folder is imported, also when no download is on its way. */
    isFolder: Boolean,
    onViewActivity: () -> Unit,
    /** Nobody knows whether they still arrive. */
    isOld: Boolean = false,
    title: @Composable RowScope.() -> Unit,
) {
    val hidden = Modifier.alpha(0f).clearAndSetSemantics {}
    val isArriving = arriving > 0 || isFolder
    Box(Modifier.fillMaxWidth().heightIn(min = 48.dp), contentAlignment = Alignment.CenterStart) {
        TitleLine(if (isArriving) hidden else Modifier, title)
        TitleLine(if (isArriving) Modifier else hidden) {
            ArrivingSongs(arriving, isFolder, isOld, onViewActivity)
        }
    }
}

@Composable
private fun TitleLine(modifier: Modifier, content: @Composable RowScope.() -> Unit) {
    Row(
        modifier = modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        content = content,
    )
}

@Composable
private fun RowScope.ArrivingSongs(arriving: Int, isFolder: Boolean, isOld: Boolean, onViewActivity: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val shown = arriving > 0 || isFolder
    val count = if (arriving > 0) arriving else MANY
    Box(Modifier.size(24.dp), contentAlignment = Alignment.Center) {
        val sign = Modifier.size(20.dp)
        when {
            shown && isOld -> CircularProgressIndicator(
                progress = { 0.9f },
                color = colors.leafText,
                strokeWidth = 2.dp,
                modifier = sign.clearAndSetSemantics {},
            )
            shown -> CircularProgressIndicator(color = colors.leafText, strokeWidth = 2.dp, modifier = sign)
        }
    }
    Text(
        text = when {
            isFolder && arriving == 0 -> stringResource(R.string.home_onboarding_folder_arriving)
            else -> pluralStringResource(R.plurals.home_onboarding_songs_arriving, count, count)
        },
        style = type.body.copy(fontWeight = FontWeight.SemiBold, lineHeight = 20.sp),
        color = colors.textPrimary,
        modifier = Modifier.weight(1f).semantics {
            heading()
            liveRegion = LiveRegionMode.Polite
        },
    )
    Box(
        modifier = Modifier
            .atMost(0.4f)
            .heightIn(min = 48.dp)
            .then(if (shown) Modifier.clickable(role = Role.Button, onClick = onViewActivity) else Modifier),
        contentAlignment = Alignment.CenterEnd,
    ) {
        Text(
            text = stringResource(R.string.home_onboarding_warming_view_activity),
            style = type.bodySm.copy(fontWeight = FontWeight.Medium),
            color = colors.textSecondary,
            textAlign = TextAlign.End,
        )
    }
}

/** Takes no more than [part] of the room that is left. */
private fun Modifier.atMost(part: Float) = layout { measurable, constraints ->
    val placeable = measurable.measure(constraints.copy(maxWidth = (constraints.maxWidth * part).toInt()))
    layout(placeable.width, placeable.height) { placeable.place(0, 0) }
}

@Composable
private fun GuideCard(content: @Composable ColumnScope.() -> Unit) {
    val colors = LocalSoulbeetColors.current
    Surface(color = colors.surfaceLow, shape = SoulbeetShapes.lg, border = BorderStroke(1.dp, colors.borderDefault)) {
        // The border lies inside the shape.
        Column(Modifier.fillMaxWidth().padding(CardInside + 1.dp), content = content)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun PlaylistLink(state: AppUiState, actions: FirstSongsActions, pageEnd: Dp, hold: GuideHold) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var missing by rememberSaveable { mutableStateOf(false) }
    val focus = remember { FocusRequester() }
    val link = state.firstSongsLink
    val focusManager = LocalFocusManager.current
    // Emptied by the import, not by the listener: the field is done and gives the focus back.
    var typed by remember { mutableStateOf(link) }
    LaunchedEffect(link) {
        if (link.isEmpty() && typed.isNotEmpty()) {
            hold.importTookFocus = true
            focusManager.clearFocus()
        }
        typed = link
    }
    val missingLink = missing && link.isBlank()
    val preview: () -> Unit = {
        missing = link.isBlank()
        if (missing) focus.requestFocusIfPresent() else actions.preview()
    }
    Text(stringResource(R.string.home_onboarding_tab_playlist_title), style = type.titleMd, color = colors.textPrimary, modifier = Modifier.semantics { heading() })
    Spacer(Modifier.height(4.dp))
    Text(stringResource(R.string.home_onboarding_playlist_sentence), style = type.bodySm, color = colors.textSecondary)
    Spacer(Modifier.height(16.dp))
    val hint = stringResource(R.string.home_onboarding_playlist_empty_url_hint)
    KeepsInSight(pageEnd) {
        LinkField(
            value = link,
            onChange = {
                missing = false
                typed = it
                actions.changeLink(it)
            },
            error = hint.takeIf { missingLink },
            onGo = preview,
            modifier = Modifier.focusRequester(focus),
        )
        Spacer(Modifier.height(8.dp))
        MainPill(
            text = stringResource(R.string.home_onboarding_playlist_preview_btn),
            onClick = preview,
            leads = true,
        )
    }
    Spacer(Modifier.height(12.dp))
    FirstNote(state, hint.takeIf { missingLink }, actions.openSettings)
    Spacer(Modifier.height(4.dp))
    Text(stringResource(R.string.home_onboarding_playlist_limits), style = type.bodySm, color = colors.textMuted)
}

/** One place for all the line under the button can say, as high as the longest of them. */
@Composable
private fun FirstNote(state: AppUiState, hint: String?, openSettings: (FirstSongsSettings) -> Unit) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    val services = stringResource(R.string.home_onboarding_playlist_services)
    val notice = noticeOf(state)
    val settings = stringResource(R.string.home_onboarding_open_settings)
    Box(Modifier.fillMaxWidth()) {
        if (hint != null || notice != null) KeepsRoom(services)
        if (hint != null) {
            Text(hint, style = style, color = colors.crimsonText, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
        } else {
            KeepsRoom(stringResource(R.string.home_onboarding_playlist_empty_url_hint))
        }
        // Whether there is a folder is known a moment later than the rest.
        KeepsRoom("${folderNotice(state)} $settings")
        if (notice != null) {
            val (text, page) = notice
            Text(
                text = buildAnnotatedString {
                    append(text)
                    if (page != null) {
                        append(" ")
                        withLink(
                            LinkAnnotation.Clickable(
                                tag = "settings",
                                styles = TextLinkStyles(SpanStyle(fontWeight = FontWeight.SemiBold, textDecoration = TextDecoration.Underline)),
                            ) { openSettings(page) },
                        ) { append(settings) }
                    }
                },
                style = style,
                color = colors.gold,
                modifier = if (hint == null) Modifier else Modifier.alpha(0f).clearAndSetSemantics {},
            )
        } else if (hint == null) {
            Text(services, style = style, color = colors.textMuted)
        }
    }
}

/** What the server cannot do yet, said before the listener tries. */
@Composable
private fun noticeOf(state: AppUiState): Pair<String, FirstSongsSettings?>? {
    return when (state.libraryStats?.navidrome) {
        FfiNavidromeLink.NOT_SET_UP -> stringResource(
            if (state.isAdmin) R.string.home_onboarding_playlist_admin_notice else R.string.home_onboarding_playlist_unconfigured_notice,
        ) to null
        FfiNavidromeLink.NOT_LINKED ->
            stringResource(R.string.home_onboarding_playlist_navidrome_notice) to FirstSongsSettings.ACCOUNT
        else -> if (state.hasMusicFolder == false) folderNotice(state) to FirstSongsSettings.LIBRARY else null
    }
}

@Composable
private fun folderNotice(state: AppUiState): String = stringResource(
    if (state.isAdmin) R.string.home_onboarding_no_folder_admin_notice else R.string.home_onboarding_no_folder_notice,
)

private val AppUiState.isAdmin get() = config.role == "admin"

/** While typing, the content stays in sight above the keyboard and the bars, which end [pageEnd] above the page's. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun KeepsInSight(pageEnd: Dp, content: @Composable ColumnScope.() -> Unit) {
    val requester = remember { BringIntoViewRequester() }
    var typing by remember { mutableStateOf(false) }
    var size by remember { mutableStateOf(IntSize.Zero) }
    val keyboard = WindowInsets.ime
    val density = LocalDensity.current
    val end by rememberUpdatedState(pageEnd)
    LaunchedEffect(typing) {
        if (typing) {
            snapshotFlow { keyboard.getBottom(density) }.combine(snapshotFlow { end to size }) { _, place -> place }
                .collectLatest { (end, size) ->
                    val below = with(density) { (end + 8.dp).toPx() }
                    requester.bringIntoView(Rect(0f, 0f, size.width.toFloat(), size.height + below))
                }
        }
    }
    Column(
        modifier = Modifier
            .bringIntoViewRequester(requester)
            .onSizeChanged { size = it }
            .onFocusChanged { typing = it.hasFocus },
        content = content,
    )
}

@Composable
private fun LinkField(value: String, onChange: (String) -> Unit, error: String?, onGo: () -> Unit, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val label = stringResource(R.string.home_onboarding_playlist_link)
    var typing by remember { mutableStateOf(false) }
    Text(
        label,
        style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
        color = colors.textPrimary,
        modifier = Modifier.clearAndSetSemantics {},
    )
    Spacer(Modifier.height(4.dp))
    BasicTextField(
        value = value,
        onValueChange = onChange,
        singleLine = true,
        textStyle = type.body.copy(color = colors.textPrimary, fontWeight = FontWeight.Normal),
        cursorBrush = SolidColor(colors.leafSolid),
        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = { onGo() }),
        modifier = modifier
            .fillMaxWidth()
            .onFocusChanged { typing = it.isFocused }
            .semantics {
                contentDescription = label
                if (error != null) error(error)
            },
        decorationBox = { text ->
            Box(
                modifier = Modifier
                    .heightIn(min = 48.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(colors.sunken)
                    .border(1.dp, if (error != null) colors.crimsonText else colors.borderDefault, RoundedCornerShape(8.dp))
                    .padding(horizontal = 14.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                // The field itself cuts a long link in the middle of a letter.
                val resting = !typing && value.isNotEmpty()
                if (value.isEmpty() || resting) {
                    Text(
                        if (resting) value else stringResource(R.string.home_onboarding_playlist_url_placeholder),
                        style = type.body,
                        fontWeight = FontWeight.Normal,
                        color = if (resting) colors.textPrimary else colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.clearAndSetSemantics {},
                    )
                }
                Box(if (resting) Modifier.alpha(0f) else Modifier) { text() }
            }
        },
    )
}

@Composable
private fun pillText(): TextStyle =
    LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.SemiBold, lineHeight = 20.sp)

@Composable
private fun Pill(fill: Color, ink: Color, onClick: () -> Unit, border: BorderStroke? = null, content: @Composable () -> Unit) {
    Surface(onClick = onClick, color = fill, contentColor = ink, shape = SoulbeetShapes.full, border = border, modifier = Modifier.fillMaxWidth()) {
        Box(Modifier.heightIn(min = 48.dp).padding(horizontal = 20.dp, vertical = 4.dp), contentAlignment = Alignment.Center) { content() }
    }
}

@Composable
private fun MainPill(
    text: String,
    onClick: () -> Unit,
    icon: ImageVector? = null,
    /** Something opens, which the chevron says. */
    leads: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    Pill(colors.leafSolid, colors.leafInk, onClick) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            ChangingWords(emptyList(), text, style = pillText(), icon = icon)
            if (leads) Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null, modifier = Modifier.size(16.dp))
        }
    }
}

/** One way to start, as a row whose whole width is the target. */
@Composable
private fun WayRow(icon: ImageVector, name: String, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(SoulbeetShapes.xs)
            .clickable(role = Role.Button, onClick = onClick)
            .heightIn(min = 56.dp)
            .padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(24.dp), contentAlignment = Alignment.Center) {
            Icon(icon, contentDescription = null, tint = colors.accentText, modifier = Modifier.size(20.dp))
        }
        Text(
            text = name,
            style = LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.SemiBold, lineHeight = 20.sp),
            color = colors.textPrimary,
            modifier = Modifier.weight(1f),
        )
        Icon(
            Icons.AutoMirrored.Filled.KeyboardArrowRight,
            contentDescription = null,
            tint = colors.textMuted,
            // The drawn edge ends on the margin, not the box around it.
            modifier = Modifier.size(20.dp).offset(x = 20.dp / 3),
        )
    }
}

@Composable
private fun breathing(): Float {
    if (rememberIsReducedMotionEnabled()) return 1f
    val alpha by rememberInfiniteTransition(label = "first_songs_reading").animateFloat(
        initialValue = 1f,
        targetValue = 0.55f,
        animationSpec = infiniteRepeatable(tween(900), RepeatMode.Reverse),
        label = "first_songs_reading_alpha",
    )
    return alpha
}

/** Grey bars in the room of [text], line by line, so that the words later land where the bars were. */
@Composable
private fun GreyWords(text: String, style: TextStyle) {
    val grey = LocalSoulbeetColors.current.surfaceHighest
    var place by remember { mutableStateOf<TextLayoutResult?>(null) }
    Text(
        text = text,
        style = style,
        color = Color.Transparent,
        onTextLayout = { place = it },
        modifier = Modifier.clearAndSetSemantics {}.drawBehind {
            val lines = place ?: return@drawBehind
            for (line in 0 until lines.lineCount) {
                val high = (lines.getLineBottom(line) - lines.getLineTop(line)) * 0.65f
                val top = (lines.getLineTop(line) + lines.getLineBottom(line) - high) / 2
                drawRoundRect(grey, Offset(0f, top), Size(lines.getLineRight(line), high), CornerRadius(4.dp.toPx()))
            }
        },
    )
}

@Composable
private fun KeepsRoom(text: String) {
    Text(text, style = LocalSoulbeetTypography.current.bodySm, modifier = Modifier.alpha(0f).clearAndSetSemantics {})
}
