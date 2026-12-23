package org.soulbeet.app

import android.content.res.Resources
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.numbersOfEqualNames

/** The device whose music the phone shows and controls. */
internal data class Elsewhere(
    val id: String,
    val name: String,
    val platform: FfiDevicePlatform,
    val playing: Boolean,
    /** It is out of reach for a moment. */
    val away: Boolean,
)

internal val AppUiState.elsewhere: Elsewhere?
    get() = controlledDevice?.let {
        Elsewhere(it.deviceId, it.name, it.platform, effectivePlayback.isPlaying, awayDevice != null)
    }

internal sealed interface PlaceMark {
    /** Bars before the words, which stand still unless it plays. */
    data class Device(val platform: FfiDevicePlatform, val playing: Boolean) : PlaceMark
    data object Warning : PlaceMark

    /** Nothing plays here. */
    data object Quiet : PlaceMark
}

/** Where the music is, in words, by the same rules as `device_words.rs` of the website. */
internal data class MusicPlace(
    val mark: PlaceMark,
    val line: String,
    val detail: String,
    /** For one line over the player, which only stands there if the music is not simply here. */
    val alone: String? = null,
    /** On its way to another device or back. */
    val moving: Boolean = false,
)

private const val LONGEST_NAME = 24

/** A name that leaves room for what is said about the device. */
internal fun shortName(name: String): String {
    val clean = name.trim()
    val length = clean.codePointCount(0, clean.length)
    if (length <= LONGEST_NAME) return clean
    return clean.substring(0, clean.offsetByCodePoints(0, LONGEST_NAME - 1)).trimEnd() + "…"
}

/**
 * The names of the other devices, by their id. [known] is the order in which the phone met them:
 * the second one of a name gets a number, and keeps it.
 */
internal class DeviceNames(known: List<String>, devices: List<FfiConnectDevice>, here: String) {
    private val names: Map<String, String> = run {
        val others = inOrderOfArrival(known, devices).filter { it.deviceId != here }
        others.zip(numbersOfEqualNames(others.map { it.name })).associate { (device, number) ->
            val name = device.name.trim()
            device.deviceId to if (number != null) "$name ($number)" else name
        }
    }

    /** [last] is how it was called when it was there. */
    fun of(id: String, last: String): String = names[id] ?: last.trim()

    fun short(end: MoveEnd) = shortName(of(end.deviceId, end.name))
}

/** A row never moves under a finger and a number never changes its owner. */
internal fun inOrderOfArrival(known: List<String>, devices: List<FfiConnectDevice>) =
    devices.sortedBy { device -> known.indexOf(device.deviceId).let { if (it < 0) Int.MAX_VALUE else it } }

/** The music as the phone shows it. */
internal class ShownMusic(
    private val res: Resources,
    private val ownName: String,
    private val names: DeviceNames,
    private val devices: List<FfiConnectDevice>,
    private val elsewhere: Elsewhere?,
    private val open: DeviceMove?,
    private val hasMusic: Boolean,
    private val playing: Boolean,
) {
    fun place(): MusicPlace = when {
        open?.isMoving == true -> moving(open)
        open != null -> notAnswered(open)
        elsewhere != null -> thereOrAway(elsewhere)
        !hasMusic -> MusicPlace(PlaceMark.Quiet, res.getString(R.string.player_devices_nothing_here), ownName.trim())
        else -> MusicPlace(
            PlaceMark.Device(FfiDevicePlatform.ANDROID, playing),
            res.playsHere(playing),
            ownName.trim(),
        )
    }

    private fun moving(open: DeviceMove): MusicPlace {
        val line = open.to?.let { res.movesTo(names.short(it)) }
            ?: res.getString(R.string.player_devices_moving_here)
        val platform = when (val to = open.to) {
            null -> FfiDevicePlatform.ANDROID
            else -> devices.firstOrNull { it.deviceId == to.deviceId }?.platform ?: FfiDevicePlatform.WEB
        }
        val detail = if (open.playing) {
            open.from?.let { res.getString(R.string.player_devices_paused_moment_on, names.short(it)) }
                ?: res.getString(R.string.player_devices_paused_moment)
        } else {
            res.getString(R.string.player_devices_stays_paused)
        }
        return MusicPlace(PlaceMark.Device(platform, playing = false), line, detail, alone = line, moving = true)
    }

    private fun notAnswered(open: DeviceMove): MusicPlace {
        val time = FormattingUtils.formatDurationMs(open.positionMs.toLong())
        val from = open.from?.let(names::short)
        val silent = open.to?.let(names::short) ?: from.orEmpty()
        val line = res.getString(R.string.player_devices_no_answer, silent)
        val detail = when {
            open.to == null -> res.playsOn(silent, elsewhere?.playing == true)
            from == null -> res.getString(R.string.player_devices_paused_at_this_phone, time)
            else -> res.getString(R.string.player_devices_paused_on_at, from, time)
        }
        val alone = if (from == null) res.getString(R.string.player_devices_no_answer_here, silent) else line
        return MusicPlace(PlaceMark.Warning, line, detail, alone)
    }

    private fun thereOrAway(there: Elsewhere): MusicPlace {
        val name = shortName(names.of(there.id, there.name))
        val playing = there.playing && !there.away
        val mark = PlaceMark.Device(there.platform, playing)
        val line = res.playsThere(name, playing, there.away)
        val detail = if (there.away) R.string.player_devices_tries_again else R.string.player_devices_control_from_here
        return MusicPlace(mark, line, res.getString(detail), alone = line)
    }
}

internal fun Resources.playsHere(playing: Boolean): String = getString(
    if (playing) R.string.player_devices_playing_this_phone else R.string.player_devices_paused_this_phone,
)

/** "Playing on Kitchen" or "Paused on Kitchen". */
internal fun Resources.playsOn(name: String, playing: Boolean): String =
    getString(if (playing) R.string.player_playing_on else R.string.player_devices_paused_on, name)

/** The same, or that the phone looks for it again. */
internal fun Resources.playsThere(name: String, playing: Boolean, away: Boolean): String =
    if (away) getString(R.string.player_connect_reconnecting, name).withThreeDotsOnce() else playsOn(name, playing)

internal fun Resources.movesTo(name: String): String =
    getString(R.string.player_devices_moving_to, name).withThreeDotsOnce()

/** A shortened name in front of the three dots of the sentence. */
private fun String.withThreeDotsOnce() = replace("……", "…")

internal fun AppUiState.deviceNames() = DeviceNames(knownDevices, connectState?.devices.orEmpty(), config.deviceId)

/** What the player says about the place of its music. */
internal fun AppUiState.musicPlace(
    res: Resources,
    move: DeviceMove?,
    names: DeviceNames = deviceNames(),
): MusicPlace {
    val shown = effectivePlayback
    return ShownMusic(
        res = res,
        ownName = config.deviceName,
        names = names,
        devices = connectState?.devices.orEmpty(),
        elsewhere = elsewhere,
        open = move,
        hasMusic = shown.currentTrackId != null || shown.queueTrackIds.isNotEmpty(),
        playing = shown.isPlaying || (shown.playWhenReady && shown.isBuffering),
    ).place()
}
