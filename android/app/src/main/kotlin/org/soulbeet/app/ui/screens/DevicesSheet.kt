package org.soulbeet.app.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.ArrowBack
import androidx.compose.material.icons.automirrored.outlined.KeyboardArrowRight
import androidx.compose.material.icons.outlined.Cast
import androidx.compose.material.icons.outlined.CastConnected
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.material.icons.outlined.KeyboardArrowDown
import androidx.compose.material.icons.outlined.KeyboardArrowUp
import androidx.compose.material.icons.outlined.PersonAdd
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Tune
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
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
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.SubcomposeLayout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.text as spokenText
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DeviceMove
import org.soulbeet.app.KnownDevice
import org.soulbeet.app.Elsewhere
import org.soulbeet.app.MemberRemoteState
import org.soulbeet.app.MoveQuestion
import org.soulbeet.app.MusicPlace
import org.soulbeet.app.PlaceMark
import org.soulbeet.app.R
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.asListed
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.app.deviceNames
import org.soulbeet.app.elsewhere
import org.soulbeet.app.givesWay
import org.soulbeet.app.inOrderOfArrival
import org.soulbeet.app.movesTo
import org.soulbeet.app.musicPlace
import org.soulbeet.app.nameAndNumber
import org.soulbeet.app.playsHere
import org.soulbeet.app.playsOn
import org.soulbeet.app.playsThere
import org.soulbeet.app.shortName
import org.soulbeet.app.snapshotOf
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.DotsMenu
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.GoOnlineWords
import org.soulbeet.app.ui.components.MenuEntry
import org.soulbeet.app.ui.components.PlayTriangle
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.SeamLightBar
import org.soulbeet.app.ui.components.SheetContent
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.devicePlatformIcon
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.leavesItsPlaceEmpty
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiMusicThere as MusicThere
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.musicThere
import org.soulbeet.media.SoulbeetMediaRepository

/** Title, card and close button start and end here. */
private val Outer = 16.dp

/** Everything in the card and in the rows, from the outer line. The border of the card is in it. */
private val Inner = 15.dp
private val Tile = 44.dp

/** A name and two lines about it, so that a longer word moves no row. Lines grow with their letters. */
private val rowHeight: Dp
    @Composable get() = with(LocalDensity.current) {
        maxOf(64.dp, 15.sp.toDp() * (20f / 15) + 13.sp.toDp() * (18f / 13) * 2 + 8.dp)
    }

/** Large letters need a line more before a word is lost. */
private val sentenceLines: Int
    @Composable get() = if (LocalDensity.current.fontScale > 1.3f) 3 else 2

/** What the listener can do with the devices. */
internal class DeviceActions(
    val moveTo: (deviceId: String, replaces: String?) -> Unit,
    /** Null takes the controls back. */
    val control: (deviceId: String?) -> Unit,
    val closeQuestion: () -> Unit,
    val tryAgain: () -> Unit,
    val stay: () -> Unit,
    val rename: (String) -> Unit,
    val reconnect: () -> Unit,
    val goOnline: () -> Unit,
    val members: MemberActions? = null,
    val cast: (android.content.Context) -> Unit = SoulbeetMediaRepository.shared::openCast,
)

/** A device in the list. A row keeps its place until Devices closes. */
private data class DeviceRow(
    val id: String,
    /** With a number if another device has the same name. */
    val name: String,
    val own: Boolean,
    val platform: FfiDevicePlatform,
    /** It left while the list was open. */
    val gone: Boolean,
    /** False when it left, or while this phone reaches nobody. */
    val there: Boolean,
    val music: MusicThere,
    val coverArtId: String?,
)

/**
 * The rows since Devices opened. This phone lies in it as well, and what plays the music is in the
 * card instead: when the music goes to a device, the way back takes the place of its row.
 */
private class DevicePlaces {
    private var order = emptyList<FfiConnectDevice>()
    private var inCard = ""
    private var last: FfiConnectState? = null
    private val said = mutableMapOf<String, FfiPlaybackSnapshot?>()

    /** What this phone heard last about the others, while it is not connected itself. */
    fun lastHeard(now: FfiConnectState?): FfiConnectState? {
        if (now != null) {
            last = now
            now.devices.forEach { said[it.deviceId] = now.snapshotOf(it.deviceId) }
        }
        return last
    }

    /** Also of a device that has left. */
    fun lastMusic(deviceId: String): FfiPlaybackSnapshot? = said[deviceId]

    /** [plays] has its place from the start, also when it is out of reach by then. */
    fun update(known: List<KnownDevice>, online: List<FfiConnectDevice>, here: FfiConnectDevice, plays: FfiConnectDevice) {
        val first = order.isEmpty()
        val playsNow = plays.deviceId
        val all = if (online.any { it.deviceId == playsNow }) online else online + plays
        val now = inOrderOfArrival(known, all).filter { it.deviceId != here.deviceId }
        val kept = order.ifEmpty { listOf(here) }
        order = kept.map { old -> (now + here).firstOrNull { it.deviceId == old.deviceId } ?: old } +
            now.filter { new -> kept.none { it.deviceId == new.deviceId } }
        if (inCard != playsNow && !first) {
            val before = order.indexOfFirst { it.deviceId == inCard }
            val after = order.indexOfFirst { it.deviceId == playsNow }
            if (before >= 0 && after >= 0) {
                order = order.toMutableList().apply { this[before] = order[after]; this[after] = order[before] }
            }
        }
        inCard = playsNow
    }

    fun all(): List<FfiConnectDevice> = order

    fun rows(): List<FfiConnectDevice> = order.filter { it.deviceId != inCard }
}

/** Where the music is, and a tap away every other place to listen. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun DevicesSheet(
    state: AppUiState,
    move: DeviceMove?,
    question: MoveQuestion?,
    artAuthority: String,
    actions: DeviceActions,
    onDismiss: () -> Unit,
    onDismissNotice: () -> Unit,
    members: MemberRemoteState = MemberRemoteState(),
) {
    val colors = LocalSoulbeetColors.current
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(state.notice, onDismissNotice)
        PlayerSheetSystemBars()
        SheetContent {
            key(state.config.account) {
                DevicesContent(state, move, question, artAuthority, actions, onDismiss, members)
            }
        }
    }
}

@Composable
internal fun DevicesContent(
    state: AppUiState,
    move: DeviceMove?,
    question: MoveQuestion?,
    artAuthority: String,
    actions: DeviceActions,
    onDismiss: () -> Unit,
    members: MemberRemoteState,
) {
    val colors = LocalSoulbeetColors.current
    val context = LocalContext.current
    val res = context.resources
    val config = state.config
    val canCast = !config.offlineOnly && state.controlledDeviceId == null && move == null && question == null
    LaunchedEffect(canCast) {
        if (canCast) SoulbeetMediaRepository.shared.prepareCast(context)
    }
    // An empty list only means that the connection is new.
    val connect = state.connectState?.takeIf { it.connected && it.devices.isNotEmpty() && !config.offlineOnly }
    val places = remember { DevicePlaces() }
    val heard = places.lastHeard(connect)
    val online = heard?.devices.orEmpty()
    val shown = state.effectivePlayback
    val movingSong = shown.currentTrackId ?: shown.queueTrackIds.firstOrNull()
    val hasMusic = movingSong != null

    val here = FfiConnectDevice(config.deviceId, config.deviceName, FfiDevicePlatform.ANDROID, false, 0L, null)
    val names = state.deviceNames()
    val elsewhere = state.elsewhere
    val plays = elsewhere?.let { FfiConnectDevice(it.id, it.name, it.platform, false, 0L, null) } ?: here
    places.update(state.knownDevices, online, here, plays)
    val music = remember(state.playback, heard, movingSong) {
        places.all().associate { device ->
            val held = if (device.deviceId == config.deviceId) state.ownMusic() else places.lastMusic(device.deviceId)
            device.deviceId to musicThere(held, movingSong)
        }
    }
    val rows = places.rows().map { device ->
        val own = device.deviceId == config.deviceId
        // Without a connection nobody knows who left.
        val gone = !own && connect != null && online.none { it.deviceId == device.deviceId }
        DeviceRow(
            id = device.deviceId,
            name = names.of(device.deviceId, device.name),
            own = own,
            platform = device.platform,
            gone = gone,
            there = own || connect != null && !gone,
            music = music.getValue(device.deviceId),
            coverArtId = if (own) state.playback.coverArtId else places.lastMusic(device.deviceId)?.coverArtId,
        )
    }
    val place = state.musicPlace(res, move)
    val none = when {
        connect != null && online.any { it.deviceId != config.deviceId } -> null
        state.offlineShown != OfflineShown.ONLINE -> NoDevices.OFFLINE
        connect != null -> NoDevices.NONE
        state.isConnectingConnectWs || state.connectState?.connected == true -> NoDevices.LOOKING
        else -> NoDevices.UNREACHABLE
    }
    val words = QuestionWords(shown.title.takeIf { it.isNotBlank() }, shown.coverArtId, elsewhere, artAuthority)
    val press = remember { PressPlace() }
    val sharing = actions.members?.takeUnless { config.offlineOnly || state.needsSignIn || members.unsupported }
    val roomForSharing = remember { sharing != null }
    val shared = if (sharing == null || members.unavailable) emptyList() else members.players
    val standing = (rows.map { it.id } + shared.map { it.grantId }) to question?.device?.deviceId
    var stood by remember { mutableStateOf(standing) }
    SideEffect {
        // A new row at the end moves none of the others.
        val (before, asked) = stood
        if (standing.first.take(before.size) != before || asked != standing.second) press.changed()
        stood = standing
    }
    // The room of the list is decided once, so that title and card stay where they are.
    val atFirst = remember { AtFirst(rows, none, words, state.knownDevices) }
    val waits = move?.takeUnless { it.isMoving }
    // Rows that keep their last words say above them why they are off.
    val cutOff = none?.takeIf { connect == null && rows.any { !it.own } }
    val goesTo = move?.takeIf { it.isMoving }?.let { it.to?.deviceId ?: config.deviceId }
    val focus = remember { FocusPlaces() }
    LaunchedEffect(focus.at, standing) {
        // The new row stands there only with the next picture.
        withFrameNanos {}
        focus.at?.requestFocusIfPresent()
    }
    // Kept here, the card and the list have other places when the phone is turned.
    var draft by rememberSaveable { mutableStateOf<String?>(null) }
    val pencil = remember { FocusRequester() }
    var toPencil by remember { mutableStateOf(false) }
    LaunchedEffect(toPencil) {
        if (!toPencil) return@LaunchedEffect
        // It stands there again only with the next picture.
        withFrameNanos {}
        pencil.requestFocusIfPresent()
        toPencil = false
    }
    val renaming = Renaming(
        draft = draft,
        pencil = pencil,
        open = { focus.at = null; draft = config.deviceName },
        type = { draft = it.take(128) },
        save = { draft?.trim()?.let(actions.rename); draft = null; toPencil = true },
        cancel = { draft = null; toPencil = true },
        leave = { draft = null },
    )

    var manage by remember { mutableStateOf(false) }
    var selected by remember { mutableStateOf<String?>(null) }
    val player = shared.firstOrNull { it.grantId == selected }
    val back = {
        manage = false
        selected = null
        press.changed()
    }
    // A song change can briefly leave a successful poll empty. Keep just the grant for two polls.
    val waiting = selected != null && player == null && sharing != null && members.access != null && !members.unavailable
    LaunchedEffect(selected, player == null, waiting, sharing == null) {
        if (waiting) delay(4_000)
        if ((selected != null && player == null) || (manage && sharing == null)) back()
    }
    if (sharing != null && (manage || player != null || waiting)) {
        BackHandler(onBack = back)
        Column(Modifier.fillMaxWidth().padding(horizontal = Outer)) {
            Header(onDismiss, if (manage) R.string.member_share else R.string.member_remote, back)
            Column(
                Modifier.verticalScroll(rememberScrollState()).padding(top = 8.dp, bottom = Outer),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (manage) {
                    MemberAccessPanel(members, sharing, connect?.devices.orEmpty(), names)
                } else if (player != null) {
                    key(player.grantId, player.session) {
                        MemberPlayerPanel(player, members.busy, sharing.control)
                    }
                } else {
                    MemberLoading()
                }
            }
        }
        return
    }

    val window = LocalConfiguration.current
    // On a screen this low everything scrolls together, or the list would have no room.
    val low = window.screenHeightDp < 480 * window.fontScale
    val card = @Composable {
        Column(
            Modifier
                .focusRequester(focus.card)
                .focusWhile(focus.at == focus.card)
                .focusable()
                .fillMaxWidth()
                .clip(SoulbeetShapes.md)
                .background(colors.surface)
                .border(1.dp, colors.borderSubtle, SoulbeetShapes.md),
        ) {
            Box {
                if (hasMusic) SongInCard(shown.title, shown.artist, shown.coverArtId, artAuthority)
                SeamLightBar(active = place.moving)
            }
            PlaceRow(
                place = place,
                canSay = everyPlace(res, config.deviceName, atFirst.names),
                // Its own name stands there only while the music is here.
                canRename = place.alone == null,
                renaming = renaming,
                typing = renaming.draft != null && elsewhere == null,
            )
        }
    }
    val beside = low && window.screenWidthDp >= 600
    val list: @Composable (room: Modifier) -> Unit = { room ->
        // Beside the card the message about missing devices needs the whole height.
        val sharedOnly = shared.isNotEmpty() && rows.isEmpty() && none == NoDevices.NONE && waits == null
        if (!beside || none == null || cutOff != null || waits != null || sharedOnly) Box(Modifier.fillMaxWidth().heightIn(min = 56.dp)) {
            val label = stringResource(when {
                sharedOnly -> R.string.member_shared
                hasMusic -> R.string.player_devices_move_to
                else -> R.string.player_devices_control_another
            })
            Text(
                text = label,
                style = text(14, 20, FontWeight.SemiBold),
                color = colors.textSecondary,
                modifier = Modifier
                    .align(Alignment.BottomStart)
                    .padding(start = Inner, end = Inner, top = 8.dp, bottom = 8.dp)
                    .leavesItsPlaceEmpty(waits != null || cutOff != null)
                    .semantics { heading() },
            )
            WhyOff(NoDevices.UNREACHABLE, state.offlineShown, actions.reconnect, actions.goOnline, Modifier.leavesItsPlaceEmpty(true))
            // Their room, whatever stands on them.
            val empty = Modifier.leavesItsPlaceEmpty(true)
            (listOf(null) + atFirst.names).forEach { from ->
                listOf(true, false).forEach { WaitsForListener(from, it, actions, empty, NoDevices.UNREACHABLE) }
            }
            if (waits != null) {
                val canTry = waits.to?.let { to -> connect != null && online.any { it.deviceId == to.deviceId } } != false
                WaitsForListener(waits.from?.let(names::short), canTry, actions, whyOff = cutOff) { focus.at = focus.card }
            } else if (cutOff != null) {
                WhyOff(
                    cutOff, state.offlineShown, actions.reconnect, actions.goOnline,
                    Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                )
            }
        }
        Box(room.fillMaxWidth()) {
            if (!beside) ListRoom(atFirst, roomForSharing)
            Column(if (low) Modifier.fillMaxWidth() else Modifier.matchParentSize().verticalScroll(rememberScrollState())) {
                rows.forEachIndexed { index, row ->
                    val after = rows.getOrNull(index - 1)
                    key(row.id) {
                        DeviceRowView(
                            row = row,
                            line = index > 0 && question?.device?.deviceId.let { it != row.id && it != after?.id },
                            hasMusic = hasMusic,
                            ownName = config.deviceName,
                            question = question?.takeIf { it.device.deviceId == row.id },
                            words = words,
                            arrives = goesTo == row.id,
                            disabled = goesTo != null,
                            press = press,
                            focus = focus,
                            place = focus.row(index),
                            renaming = renaming,
                            actions = actions,
                        )
                    }
                }
                if (none != null && cutOff == null && !sharedOnly) {
                    NoDevicesRow(none, elsewhere == null && shown.isPlaying, state.offlineShown, actions.reconnect, actions.goOnline)
                }
                if (shared.isNotEmpty()) {
                    if (!sharedOnly) Text(
                        stringResource(R.string.member_shared),
                        style = text(14, 20, FontWeight.SemiBold), color = colors.textSecondary,
                        modifier = Modifier.padding(start = Inner, end = Inner, top = 16.dp, bottom = 8.dp).semantics { heading() },
                    )
                    shared.forEach { device ->
                        key(device.grantId) {
                            Row(
                                Modifier.fillMaxWidth().clip(SoulbeetShapes.md)
                                    .pressable(press, enabled = move == null && question == null) {
                                        renaming.leave()
                                        selected = device.grantId
                                    }
                                    .heightIn(min = rowHeight).padding(horizontal = Inner, vertical = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                Box(Modifier.size(Tile).background(colors.leafSurface, SoulbeetShapes.md), Alignment.Center) {
                                    PlayingBars(colors.leafText, still = !device.playing)
                                }
                                Column(Modifier.weight(1f)) {
                                    DeviceName(device.deviceName)
                                    Text(device.owner, style = text(13, 18), color = colors.textSecondary)
                                }
                                Icon(Icons.AutoMirrored.Outlined.KeyboardArrowRight, null, tint = colors.textSecondary)
                            }
                        }
                    }
                }
            }
        }
    }
    val shareButton = @Composable {
        if (sharing != null || roomForSharing) {
            Spacer(Modifier.height(8.dp))
            if (sharing != null && members.unavailable) MemberUnavailable(sharing.refresh)
            WideButton(
                stringResource(R.string.member_share), colors.surface, colors.textPrimary,
                Modifier.fillMaxWidth().leavesItsPlaceEmpty(sharing == null),
                Icons.Outlined.PersonAdd, BorderStroke(1.dp, colors.borderDefault),
            ) {
                if (press.press()) {
                    renaming.leave()
                    manage = true
                }
            }
        }
    }
    Column(Modifier.fillMaxWidth().remembersPresses(press).then(focus.untilMoved).padding(horizontal = Outer)) {
        Header(
            onDismiss,
            showCast = state.playback.castAvailable && (canCast || state.playback.castName != null),
            connected = state.playback.castName != null,
            onCast = { actions.cast(context) },
        )
        Spacer(Modifier.height(8.dp))
        if (beside) {
            Row(Modifier.weight(1f, fill = false), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) { card() }
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState())) {
                    list(Modifier)
                    shareButton()
                }
            }
        } else {
            val both = Modifier.weight(1f, fill = false)
            // Large letters need the room that it takes from the actions above.
            val shareScrolls = low && window.fontScale > 1f
            Column(if (low) both.verticalScroll(rememberScrollState()) else both) {
                card()
                list(if (low) Modifier else Modifier.weight(1f, fill = false))
                if (shareScrolls) shareButton()
            }
            if (!shareScrolls) shareButton()
        }
        Spacer(Modifier.height(16.dp))
    }
}

/**
 * What was pressed may leave with its row or its question. Then what stands in its place takes the
 * focus, or the card when nothing does.
 */
private class FocusPlaces {
    val card = FocusRequester()
    private val rows = mutableMapOf<Int, FocusRequester>()

    fun row(index: Int) = rows.getOrPut(index) { FocusRequester() }

    var at by mutableStateOf<FocusRequester?>(null)

    /** The listener has gone on with the keys. */
    val untilMoved = Modifier.onPreviewKeyEvent {
        if (it.type == KeyEventType.KeyDown && it.key in MovesFocus) at = null
        false
    }
}

private val MovesFocus = setOf(Key.DirectionUp, Key.DirectionDown, Key.DirectionLeft, Key.DirectionRight, Key.Tab)

/** What has the focus keeps it, whatever becomes of it. */
@Composable
private fun Modifier.focusWhile(may: Boolean): Modifier {
    var has by remember { mutableStateOf(false) }
    return onFocusChanged { has = it.isFocused }.focusProperties {
        // Never true: a row that is touched must not take the focus.
        if (!may && !has) canFocus = false
    }
}

/** What Devices showed when it opened. */
private class AtFirst(
    val rows: List<DeviceRow>,
    val none: NoDevices?,
    val words: QuestionWords,
    known: List<KnownDevice>,
) {
    /** The other devices, also those that may come back. */
    val names = (known.map { it.label } + listOfNotNull(words.elsewhere?.name)).distinct().map { shortName(it) }
}

/** What this phone holds itself, also while it shows another device. */
private fun AppUiState.ownMusic(): FfiPlaybackSnapshot =
    buildPlaybackSnapshotFromState(playback, 0L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF)
        .asListed(config.deviceId, connectState)

@Composable
private fun text(size: Number, line: Number, weight: FontWeight = FontWeight.Normal): TextStyle =
    LocalSoulbeetTypography.current.bodySm.copy(
        fontSize = size.toFloat().sp, lineHeight = line.toFloat().sp, fontWeight = weight,
    )

@Composable
private fun Header(
    onDismiss: () -> Unit,
    title: Int = R.string.player_devices_title,
    back: (() -> Unit)? = null,
    showCast: Boolean = false,
    connected: Boolean = false,
    onCast: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    Row(Modifier.fillMaxWidth().heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
        if (back != null) {
            IconButton(onClick = back, modifier = Modifier.offset(x = (-12).dp).size(48.dp)) {
                Icon(Icons.AutoMirrored.Outlined.ArrowBack, stringResource(R.string.modal_back), tint = colors.textSecondary)
            }
        }
        BoxWithConstraints(Modifier.weight(1f)) {
            val words = stringResource(title)
            val style = LocalSoulbeetTypography.current.titleMd.copy(
                fontSize = 20.sp, lineHeight = 28.sp, fontWeight = FontWeight.Bold,
            )
            // Allow two lines, but keep even long translated words together between the two icons.
            val longest = rememberTextMeasurer().measure(words, style).multiParagraph.intrinsics.minIntrinsicWidth
            val scale = if (longest > constraints.maxWidth) constraints.maxWidth * 0.98f / longest else 1f
            Text(
                text = words,
                style = with(LocalDensity.current) {
                    style.copy(
                        fontSize = (style.fontSize.toDp() * scale).toSp(),
                        lineHeight = (style.lineHeight.toDp() * scale).toSp(),
                    )
                },
                color = colors.textPrimary,
                modifier = Modifier.semantics { heading() },
            )
        }
        if (showCast) {
            val label = stringResource(R.string.player_google_cast)
            val window = LocalConfiguration.current
            val short = window.screenWidthDp < 324 * window.fontScale
            val tint = if (connected) colors.leafText else colors.textPrimary
            Row(
                Modifier.heightIn(min = 48.dp).clip(SoulbeetShapes.md)
                    .clickable(role = Role.Button, onClick = onCast).padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(
                    if (connected) Icons.Outlined.CastConnected else Icons.Outlined.Cast,
                    contentDescription = label.takeIf { short }, tint = tint, modifier = Modifier.size(24.dp),
                )
                if (!short) Text(label, color = tint, style = text(14, 20, FontWeight.SemiBold))
            }
        }
        // The cross ends on the outer line, its button reaches over it.
        IconButton(onClick = onDismiss, modifier = Modifier.offset(x = 17.dp).size(48.dp)) {
            Icon(
                Icons.Outlined.Close,
                contentDescription = stringResource(R.string.android_common_close),
                tint = colors.textSecondary,
                modifier = Modifier.size(24.dp),
            )
        }
    }
}

@Composable
private fun SongInCard(title: String, artist: String, coverArtId: String?, artAuthority: String) {
    val colors = LocalSoulbeetColors.current
    Column {
        Row(
            Modifier.fillMaxWidth().padding(horizontal = Inner, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TrackArtwork(
                coverArtId, artAuthority, title, 60.dp,
                Modifier.clearAndSetSemantics {}, shape = SoulbeetShapes.sm,
            )
            Column(Modifier.weight(1f).padding(start = 12.dp)) {
                Text(
                    title, style = text(17, 24, FontWeight.SemiBold), color = colors.textPrimary,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
                Text(
                    artist, style = text(13, 18), color = colors.textSecondary,
                    maxLines = 1, overflow = TextOverflow.Ellipsis,
                )
            }
        }
        HorizontalDivider(color = colors.borderSubtle, modifier = Modifier.padding(horizontal = Inner))
    }
}

/** One thing the card can say. [narrow] leaves the place of the pencil free. */
private data class PlaceSaid(val line: String, val detail: String, val narrow: Boolean = false)

/** Everything the card can say about the devices that were there when it opened. */
private fun everyPlace(
    res: android.content.res.Resources,
    ownName: String,
    others: List<String>,
): List<PlaceSaid> {
    val longest = others.maxByOrNull { it.length }.orEmpty()
    val controls = res.getString(R.string.player_devices_control_from_here)
    return listOf(true, false).map { PlaceSaid(res.playsHere(it), ownName, narrow = true) } + others.flatMap { name ->
        val noAnswer = res.getString(R.string.player_devices_no_answer, name)
        listOf(
            PlaceSaid(res.playsOn(name, playing = true), controls),
            PlaceSaid(res.playsOn(name, playing = false), controls),
            PlaceSaid(res.playsThere(name, playing = false, away = false, hasMusic = false), controls),
            PlaceSaid(
                res.playsThere(name, playing = false, away = true), res.getString(R.string.player_devices_tries_again),
            ),
            PlaceSaid(res.movesTo(name), res.getString(R.string.player_devices_paused_moment)),
            PlaceSaid(res.movesTo(name), res.getString(R.string.player_devices_stays_paused)),
            PlaceSaid(res.movesTo(name), res.getString(R.string.player_devices_paused_moment_on, longest)),
            PlaceSaid(
                res.getString(R.string.player_devices_moving_here),
                res.getString(R.string.player_devices_paused_moment_on, name),
            ),
            PlaceSaid(noAnswer, res.getString(R.string.player_devices_paused_at_this_phone, "00:00")),
            PlaceSaid(noAnswer, res.getString(R.string.player_devices_paused_on_at, longest, "00:00")),
            PlaceSaid(noAnswer, res.playsOn(name, playing = true)),
            PlaceSaid(noAnswer, res.playsOn(name, playing = false)),
        )
    }
}

@Composable
private fun PlaceRow(
    place: MusicPlace,
    canSay: List<PlaceSaid>,
    canRename: Boolean,
    renaming: Renaming,
    typing: Boolean,
) {
    val colors = LocalSoulbeetColors.current
    val mark = place.mark
    val (tone, surface) = when (mark) {
        is PlaceMark.Device -> colors.leafText to colors.leafSurface
        PlaceMark.Warning -> colors.gold to colors.goldSurface
        PlaceMark.Quiet -> colors.textSecondary to colors.surfaceHighest
    }
    Box(Modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = rowHeight).padding(start = Inner, end = Inner, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            DeviceTile(
                icon = when (mark) {
                    is PlaceMark.Device -> if (mark.cast) Icons.Outlined.CastConnected else devicePlatformIcon(mark.platform)
                    PlaceMark.Warning -> Icons.Outlined.WarningAmber
                    PlaceMark.Quiet -> devicePlatformIcon(FfiDevicePlatform.ANDROID)
                },
                tint = tone,
                surface = surface,
            )
            Spacer(Modifier.width(12.dp))
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                canSay.filter { it.line != place.line || it.detail != place.detail }.forEach { PlaceWords(it, bars = true, hidden = true) }
                PlaceWords(
                    PlaceSaid(place.line, place.detail, canRename),
                    bars = mark != PlaceMark.Quiet,
                    tone = if (mark == PlaceMark.Quiet) colors.textPrimary else tone,
                    playing = mark is PlaceMark.Device && mark.playing,
                    hidden = typing,
                    modifier = Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
                )
                if (typing) RenameField(renaming)
            }
        }
        if (canRename && !typing) {
            IconButton(
                onClick = renaming.open,
                modifier = Modifier.align(Alignment.CenterEnd).focusRequester(renaming.pencil).size(48.dp),
            ) {
                Icon(
                    Icons.Outlined.Edit,
                    contentDescription = stringResource(R.string.player_connect_rename_aria),
                    tint = colors.textSecondary,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}

@Composable
private fun PlaceWords(
    said: PlaceSaid,
    bars: Boolean,
    modifier: Modifier = Modifier,
    tone: Color = Color.Unspecified,
    playing: Boolean = false,
    hidden: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    Column(
        (if (hidden) Modifier.leavesItsPlaceEmpty(true) else modifier)
            .padding(end = if (said.narrow) 36.dp else 0.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (bars) {
                PlayingBars(tone, still = !playing)
                Spacer(Modifier.width(8.dp))
            }
            Text(
                said.line, style = text(14, 20, FontWeight.SemiBold), color = tone,
                maxLines = sentenceLines, overflow = TextOverflow.Ellipsis,
            )
        }
        Text(
            said.detail, style = text(13, 18), color = colors.textSecondary,
            maxLines = sentenceLines, overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun DeviceTile(icon: ImageVector, tint: Color, surface: Color) {
    Box(
        Modifier.size(Tile).clip(SoulbeetShapes.md).background(surface),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(20.dp))
    }
}

/** The name of this phone while it is typed. [draft] is null while nobody does. */
private class Renaming(
    val draft: String?,
    /** Where the renaming starts, and where the focus goes when it ends. */
    val pencil: FocusRequester,
    val open: () -> Unit,
    val type: (String) -> Unit,
    val save: () -> Unit,
    val cancel: () -> Unit,
    /** The listener has pressed something else. */
    val leave: () -> Unit,
)

/** Lies over the words, which keep their room. */
@Composable
private fun RenameField(renaming: Renaming, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    // Back leaves the name first and Devices after that.
    BackHandler(onBack = renaming.cancel)
    val draft = renaming.draft.orEmpty()
    val empty = draft.isBlank()
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocusIfPresent() }
    val label = stringResource(R.string.player_connect_rename_aria)
    Row(modifier.offset(x = Inner), verticalAlignment = Alignment.CenterVertically) {
        BasicTextField(
            value = draft,
            onValueChange = renaming.type,
            singleLine = true,
            textStyle = text(15, 20, FontWeight.Medium).copy(color = colors.textPrimary),
            cursorBrush = SolidColor(colors.leafGlow),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { if (!empty) renaming.save() }),
            modifier = Modifier.weight(1f).focusRequester(focus).semantics { contentDescription = label },
            decorationBox = { field ->
                Box(
                    Modifier
                        .heightIn(min = 44.dp)
                        .border(1.dp, if (empty) colors.crimsonText else colors.borderDefault, SoulbeetShapes.sm)
                        .padding(horizontal = 12.dp),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    if (draft.isEmpty()) {
                        Text(
                            stringResource(R.string.player_devices_name_empty),
                            style = text(13, 18), color = colors.textSecondary, maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    field()
                }
            },
        )
        IconButton(onClick = renaming.save, enabled = !empty, modifier = Modifier.size(48.dp)) {
            Icon(
                Icons.Outlined.Check, stringResource(R.string.player_connect_save_name_aria),
                Modifier.size(20.dp).alpha(if (empty) 0.5f else 1f), tint = colors.leafText,
            )
        }
        IconButton(onClick = renaming.cancel, modifier = Modifier.offset(x = (-8).dp).size(48.dp)) {
            Icon(
                Icons.Outlined.Close, stringResource(R.string.player_connect_cancel_rename_aria),
                Modifier.size(20.dp), tint = colors.textSecondary,
            )
        }
    }
}

/** Nobody answered. The buttons lie where the label of the list was, so nothing below them moves. */
@Composable
private fun BoxScope.WaitsForListener(
    from: String?,
    canTry: Boolean,
    actions: DeviceActions,
    modifier: Modifier = Modifier,
    whyOff: NoDevices? = null,
    onPress: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val stay = from?.let { stringResource(R.string.player_devices_play_on, it) } ?: stringResource(R.string.player_play_here)
    val again = stringResource(R.string.player_devices_try_again)
    val first = @Composable { place: Modifier ->
        WideButton(stay, colors.leafSolid, colors.leafInk, place, PlayTriangle) {
            onPress()
            actions.stay()
        }
    }
    val second = @Composable { place: Modifier ->
        if (canTry) {
            val line = BorderStroke(1.dp, colors.borderDefault)
            WideButton(again, colors.surface, colors.textPrimary, place, border = line) {
                onPress()
                actions.tryAgain()
            }
        } else {
            Text(
                whyOff?.let { stringResource(it.title) }.orEmpty(), style = text(13, 18), color = colors.textSecondary,
                modifier = place,
            )
        }
    }
    val large = LocalDensity.current.fontScale > 1f
    BoxWithConstraints(
        modifier.align(if (large) Alignment.TopCenter else Alignment.BottomCenter).fillMaxWidth().padding(top = 8.dp),
    ) {
        val style = text(14, 20, FontWeight.SemiBold)
        val half = (maxWidth - 8.dp) / 2 - ButtonPadding * 2
        // Try again counts even where it is not shown, or both would change places when a device leaves.
        if (!large || listOf(stay, again).all { (linesFor(it, style, half) ?: 3) <= 2 }) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                first(Modifier.weight(1f))
                second(Modifier.weight(1f).then(if (canTry) Modifier else Modifier.align(Alignment.CenterVertically)))
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                first(Modifier.fillMaxWidth())
                second(Modifier.fillMaxWidth().heightIn(min = 48.dp).wrapContentHeight())
            }
        }
    }
}

private val ButtonPadding = 8.dp

/** The icon is the first to go when the words need the room. */
@Composable
private fun WideButton(
    words: String,
    surface: Color,
    ink: Color,
    modifier: Modifier,
    icon: ImageVector? = null,
    border: BorderStroke? = null,
    onClick: () -> Unit,
) {
    Surface(onClick, modifier.heightIn(min = 48.dp), shape = ButtonShape, color = surface, border = border) {
        Box(Modifier.padding(horizontal = ButtonPadding, vertical = 4.dp), contentAlignment = Alignment.Center) {
            IconIfItFits(icon, ink) {
                // In sp, large text hardly gets any smaller.
                val letters = with(LocalDensity.current) { (14.sp.toDp() * it).toSp().value }
                Text(
                    words, style = text(letters, letters * 20 / 14, FontWeight.SemiBold), color = ink,
                    textAlign = TextAlign.Center,
                )
            }
        }
    }
}

/** [words] get the size at which their longest word fits into one line. */
@Composable
private fun IconIfItFits(icon: ImageVector?, tint: Color, words: @Composable (size: Float) -> Unit) {
    SubcomposeLayout { constraints ->
        val gap = 6.dp.roundToPx()
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val whole = subcompose(0) { words(1f) }.single()
        val longest = whole.minIntrinsicWidth(loose.maxHeight)
        val text = if (longest <= loose.maxWidth) whole else subcompose(1) { words(loose.maxWidth.toFloat() / longest * 0.98f) }.single()
        val sign = icon?.let {
            subcompose(2) { Icon(it, contentDescription = null, tint = tint, modifier = Modifier.size(18.dp)) }.single()
        }
        val fits = sign != null &&
            whole.maxIntrinsicWidth(loose.maxHeight) + gap + 18.dp.roundToPx() <= constraints.maxWidth
        val placedText = text.measure(loose)
        val placedSign = if (fits) sign?.measure(loose) else null
        val start = placedSign?.let { it.width + gap } ?: 0
        val height = maxOf(placedText.height, placedSign?.height ?: 0)
        layout(start + placedText.width, height) {
            placedSign?.placeRelative(0, (height - placedSign.height) / 2)
            placedText.placeRelative(start, (height - placedText.height) / 2)
        }
    }
}

@Composable
private fun stateLine(row: DeviceRow, ownName: String, song: String?): String {
    val music = row.music
    val (playing, title) = when (music) {
        MusicThere.Nothing -> false to null
        is MusicThere.Same -> music.playing to song
        is MusicThere.Own -> music.playing to music.title
    }
    return when {
        row.own -> ownName
        row.gone -> stringResource(R.string.player_devices_gone)
        music == MusicThere.Nothing -> stringResource(R.string.player_devices_nothing)
        else -> {
            val state = stringResource(if (playing) R.string.player_connect_playing else R.string.player_connect_paused)
            listOfNotNull(state, title).joinToString(" · ")
        }
    }
}

/** One guard for the whole list. [focused] is off as well, but holds or gets the focus. */
@Composable
private fun Modifier.pressable(press: PressPlace, enabled: Boolean, focused: Boolean = false, onClick: () -> Unit): Modifier =
    semantics { if (!enabled) disabled() }
        .focusWhile(enabled || focused)
        .clickable(null, if (enabled) LocalIndication.current else null, role = Role.Button) {
            if (enabled && press.press()) onClick()
        }

/** Any press in here counts as the last one, also one beside a button or on a row that is off. */
private fun Modifier.remembersPresses(press: PressPlace): Modifier = pointerInput(press) {
    awaitEachGesture {
        // Final comes after the button under the finger has asked about the press before.
        val down = awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Final)
        var tap = true
        do {
            val event = awaitPointerEvent(PointerEventPass.Final)
            tap = tap && event.changes.all { (it.position - down.position).getDistance() <= viewConfiguration.touchSlop }
        } while (event.changes.any { it.pressed })
        if (tap) press.changed()
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun DeviceRowView(
    row: DeviceRow,
    line: Boolean,
    hasMusic: Boolean,
    ownName: String,
    question: MoveQuestion?,
    words: QuestionWords,
    arrives: Boolean,
    disabled: Boolean,
    press: PressPlace,
    focus: FocusPlaces,
    place: FocusRequester,
    renaming: Renaming,
    actions: DeviceActions,
) {
    val colors = LocalSoulbeetColors.current
    val open = question != null
    val asks = hasMusic && row.there && row.music is MusicThere.Own
    val name = if (row.own) stringResource(R.string.player_devices_this_phone) else row.name
    val state = when {
        open && row.gone -> stateLine(row, ownName, words.song)
        open && row.own -> stringResource(R.string.player_devices_what_here)
        open -> stringResource(R.string.player_devices_what_there)
        else -> stateLine(row, ownName, words.song)
    }
    val intoView = remember { BringIntoViewRequester() }
    val act = {
        renaming.leave()
        focus.at = place
        if (open) actions.closeQuestion() else actions.moveTo(row.id, null)
    }
    LaunchedEffect(open) { if (open) press.whileMoving(intoView::bringIntoView) }
    Column(
        Modifier
            .fillMaxWidth()
            .bringIntoViewRequester(intoView)
            .then(
                if (open) {
                    Modifier.background(colors.surface, SoulbeetShapes.md).border(1.dp, colors.borderDefault, SoulbeetShapes.md)
                } else {
                    Modifier
                },
            ),
    ) {
        Box(Modifier.fillMaxWidth()) {
            if (line) HorizontalDivider(color = colors.borderSubtle, modifier = Modifier.padding(horizontal = Inner))
            if (row.own && renaming.draft != null) {
                Row(
                    Modifier.fillMaxWidth().heightIn(min = rowHeight).padding(horizontal = Inner),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    DeviceTile(devicePlatformIcon(row.platform), colors.textPrimary, colors.surfaceHighest)
                    Spacer(Modifier.width(12.dp))
                    RenameField(renaming, Modifier.weight(1f))
                }
                return@Box
            }
            Row(
                Modifier
                    .fillMaxWidth()
                    .clip(SoulbeetShapes.md)
                    .semantics {
                        if (open) collapse { act(); true } else if (asks && !disabled) expand { act(); true }
                    }
                    .focusRequester(place)
                    .pressable(press, enabled = open || (row.there && !disabled), focused = focus.at == place, act)
                    .alpha(if (!row.there || (disabled && !arrives)) 0.45f else 1f)
                    .heightIn(min = rowHeight)
                    .padding(start = Inner, end = 36.dp, top = 4.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                DeviceTile(devicePlatformIcon(row.platform), colors.textPrimary, colors.surfaceHighest)
                Column(Modifier.weight(1f).padding(start = 12.dp)) {
                    DeviceName(name)
                    Text(
                        state, style = text(13, 18), color = colors.textSecondary,
                        maxLines = 2, overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Box(Modifier.align(Alignment.CenterEnd)) {
                when {
                    arrives -> CircularProgressIndicator(
                        color = colors.leafText, strokeWidth = 2.dp,
                        modifier = Modifier.padding(end = Inner).size(20.dp),
                    )
                    asks || open -> Icon(
                        if (open) Icons.Outlined.KeyboardArrowUp else Icons.Outlined.KeyboardArrowDown,
                        contentDescription = null,
                        tint = colors.textSecondary,
                        modifier = Modifier.padding(end = 10.dp).size(20.dp).alpha(if (disabled) 0.45f else 1f),
                    )
                    row.there && (hasMusic || row.own) ->
                        RowMenu(row, name, words, !disabled, renaming, { focus.at = place }, actions)
                }
            }
        }
        if (question != null) WhichMusic(row, question.held, words, hasMusic, press, { focus.at = place }, actions)
    }
}

/** On one line. The name gives way, never the number behind it. */
@Composable
private fun DeviceName(name: String) {
    val (words, number) = nameAndNumber(name)
    val style = text(15, 20, FontWeight.SemiBold)
    val color = LocalSoulbeetColors.current.textPrimary
    Row(Modifier.clearAndSetSemantics { spokenText = AnnotatedString(name) }) {
        Text(
            words, Modifier.weight(1f, fill = false), style = style, color = color,
            maxLines = 1, overflow = TextOverflow.Ellipsis,
        )
        if (number.isNotEmpty()) Text(number, style = style, color = color, maxLines = 1)
    }
}

@Composable
private fun RowMenu(
    row: DeviceRow,
    name: String,
    words: QuestionWords,
    enabled: Boolean,
    renaming: Renaming,
    onChoose: () -> Unit,
    actions: DeviceActions,
) {
    val control = { id: String? ->
        onChoose()
        actions.control(id)
    }
    DotsMenu(
        label = stringResource(R.string.player_devices_more, name),
        title = name,
        enabled = enabled,
        dotsToEnd = Inner,
        modifier = Modifier
            .alpha(if (enabled) 1f else 0.45f)
            .then(if (row.own) Modifier.focusRequester(renaming.pencil) else Modifier),
    ) {
        if (row.own) {
            words.elsewhere?.let {
                val stop = stringResource(R.string.player_devices_stop_controlling, shortName(it.name))
                MenuEntry(Icons.Outlined.Close, stop, onClick = { control(null) })
            }
            MenuEntry(Icons.Outlined.Edit, stringResource(R.string.player_devices_rename_this_phone), onClick = renaming.open)
        } else {
            val only = stringResource(R.string.player_devices_control_only)
            MenuEntry(Icons.Outlined.Tune, only, onClick = { control(row.id) })
        }
    }
}

/** What the question says about the music that moves. */
private data class QuestionWords(
    val song: String?,
    val coverArtId: String?,
    val elsewhere: Elsewhere?,
    val artAuthority: String,
)

/** Which music should play on a device that has its own. */
@Composable
private fun WhichMusic(
    row: DeviceRow,
    held: FfiPlaybackSnapshot,
    words: QuestionWords,
    hasMusic: Boolean,
    press: PressPlace,
    onChoose: () -> Unit,
    actions: DeviceActions,
) {
    val title = (musicThere(held, null) as? MusicThere.Own)?.title
    WhichMusic(
        row, title, held.coverArtId, words,
        move = Modifier.pressable(press, row.there && hasMusic) {
            onChoose()
            actions.moveTo(row.id, held.givesWay())
        },
        stay = Modifier.pressable(press, row.there) {
            onChoose()
            actions.control(row.id.takeUnless { _ -> row.own })
        },
    )
}

@Composable
private fun WhichMusic(
    row: DeviceRow,
    title: String?,
    coverArtId: String?,
    words: QuestionWords,
    move: Modifier = Modifier,
    stay: Modifier = Modifier,
) {
    val from = words.elsewhere?.let { shortName(it.name) }
    val name = shortName(row.name)
    val ownQueue = stringResource(R.string.player_devices_own_queue)
    val replaces = title?.let { stringResource(R.string.player_devices_replaces, it) }
        ?: stringResource(R.string.player_devices_replaces_queue)
    val moves = when {
        from == null -> stringResource(R.string.player_devices_leaves_this_phone)
        row.own -> stringResource(R.string.player_devices_comes_from, from)
        else -> stringResource(R.string.player_devices_leaves, from)
    }
    val stays = when {
        row.own -> listOfNotNull(
            stringResource(R.string.player_devices_already_here),
            words.elsewhere?.takeIf { it.playing && !it.away }?.let {
                stringResource(R.string.player_devices_keeps_playing, shortName(it.name))
            },
        )
        else -> listOf(
            stringResource(R.string.player_devices_already_there),
            stringResource(
                if (from != null) R.string.player_devices_you_control else R.string.player_devices_pauses_this_phone, name,
            ),
        )
    }
    Column(
        Modifier.fillMaxWidth().padding(start = Inner, end = Inner, bottom = 14.dp).alpha(if (row.there) 1f else 0.45f),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Choice(words.coverArtId, words.artAuthority, words.song ?: ownQueue, "$moves $replaces", move)
        Choice(coverArtId, words.artAuthority, title ?: ownQueue, stays.joinToString(" "), stay)
    }
}

@Composable
private fun Choice(coverArtId: String?, artAuthority: String, title: String, words: String, pressed: Modifier) {
    val colors = LocalSoulbeetColors.current
    Row(
        Modifier
            .fillMaxWidth()
            .clip(SoulbeetShapes.md)
            .background(colors.surfaceHighest.copy(alpha = 0.7f))
            .then(pressed)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TrackArtwork(coverArtId, artAuthority, title, 48.dp, Modifier.clearAndSetSemantics {}, shape = SoulbeetShapes.sm)
        Column(Modifier.weight(1f).padding(start = 12.dp)) {
            Text(
                title, style = text(15, 20, FontWeight.SemiBold), color = colors.textPrimary,
                maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            Text(words, style = text(13, 18), color = colors.textSecondary)
        }
    }
}

/** What stands in the place of the rows when no other device is there. */
private enum class NoDevices(val title: Int) {
    LOOKING(R.string.player_devices_looking),
    UNREACHABLE(R.string.player_devices_unreachable),
    OFFLINE(R.string.player_devices_offline),
    NONE(R.string.player_devices_none),
}

/** In the line above rows that are off. */
@Composable
private fun BoxScope.WhyOff(
    none: NoDevices,
    offline: OfflineShown,
    onReconnect: () -> Unit,
    onGoOnline: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val bad = none == NoDevices.UNREACHABLE
    Row(
        modifier.align(Alignment.BottomStart).fillMaxWidth().padding(start = Inner, top = 8.dp),
        verticalAlignment = Alignment.Bottom,
    ) {
        Text(
            stringResource(none.title), style = text(14, 20, FontWeight.SemiBold),
            color = if (bad) colors.gold else colors.textSecondary,
            modifier = Modifier.weight(1f).padding(bottom = 8.dp),
        )
        if (bad) {
            // On the line of the words, which stand where the label of the list was.
            IconButton(onClick = onReconnect, modifier = Modifier.offset(y = 6.dp).size(48.dp)) {
                Icon(
                    Icons.Outlined.Refresh, stringResource(R.string.android_transfers_reconnect),
                    Modifier.size(20.dp), tint = colors.leafText,
                )
            }
        }
        if (none == NoDevices.OFFLINE) Box(Modifier.offset(y = 6.dp)) { GoOnlineWords(offline, onGoOnline) }
    }
}

@Composable
private fun NoDevicesRow(
    none: NoDevices,
    musicStays: Boolean,
    offline: OfflineShown = OfflineShown.ON,
    onReconnect: () -> Unit = {},
    onGoOnline: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val hint = when (none) {
        NoDevices.LOOKING -> null
        NoDevices.OFFLINE -> R.string.player_devices_offline_hint
        NoDevices.NONE -> R.string.player_devices_none_hint
        NoDevices.UNREACHABLE ->
            if (musicStays) R.string.player_devices_music_stays else R.string.player_devices_tries_again
    }
    val bad = none == NoDevices.UNREACHABLE
    Row(
        Modifier.fillMaxWidth().heightIn(min = rowHeight).padding(horizontal = Inner, vertical = 10.dp),
        verticalAlignment = if (hint == null) Alignment.CenterVertically else Alignment.Top,
    ) {
        if (none == NoDevices.LOOKING) {
            Box(Modifier.size(Tile).clip(SoulbeetShapes.md).background(colors.surfaceHighest), Alignment.Center) {
                CircularProgressIndicator(color = colors.leafText, strokeWidth = 2.dp, modifier = Modifier.size(20.dp))
            }
        } else {
            DeviceTile(
                when (none) {
                    NoDevices.UNREACHABLE -> Icons.Outlined.WarningAmber
                    NoDevices.OFFLINE -> Icons.Outlined.CloudOff
                    else -> devicePlatformIcon(FfiDevicePlatform.ANDROID)
                },
                if (bad) colors.gold else colors.textSecondary,
                if (bad) colors.goldSurface else colors.surfaceHighest,
            )
        }
        Column(Modifier.weight(1f).padding(start = 12.dp)) {
            Text(stringResource(none.title), style = text(15, 20, FontWeight.SemiBold), color = colors.textPrimary)
            hint?.let { Text(stringResource(it), style = text(13, 18), color = colors.textSecondary) }
            if (none == NoDevices.OFFLINE) GoOnlineWords(offline, onGoOnline)
            if (bad) {
                Box(
                    Modifier
                        .offset(x = (-8).dp)
                        .clip(SoulbeetShapes.sm)
                        .clickable(role = Role.Button, onClick = onReconnect)
                        .heightIn(min = 48.dp)
                        .padding(horizontal = 8.dp),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    Text(
                        stringResource(R.string.android_transfers_reconnect),
                        style = text(13, 18, FontWeight.SemiBold), color = colors.leafText,
                    )
                }
            }
        }
    }
}

/** Reserve room for a question or the first shared player, without moving the listener's rows. */
@Composable
private fun ListRoom(atFirst: AtFirst, roomForSharing: Boolean) {
    Column(Modifier.fillMaxWidth().heightIn(min = rowHeight * 2).leavesItsPlaceEmpty(true)) {
        Spacer(Modifier.height(rowHeight * atFirst.rows.size))
        atFirst.none?.let { NoDevicesRow(it, musicStays = true) }
        Box {
            if (roomForSharing && atFirst.rows.isNotEmpty()) Spacer(Modifier.height(rowHeight + 44.dp))
            atFirst.rows.forEach { row ->
                val music = row.music as? MusicThere.Own ?: return@forEach
                WhichMusic(row, music.title, null, atFirst.words)
            }
        }
    }
}
