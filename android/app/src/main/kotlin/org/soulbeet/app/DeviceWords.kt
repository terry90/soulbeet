package org.soulbeet.app

import android.content.res.Resources
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiKnownDevice
import org.soulbeet.core.meetDevices
import org.soulbeet.media.MediaPlaybackUiState

/** The device whose music the phone shows and controls. */
internal data class Elsewhere(
    val id: String,
    /** With its number if another device has the same name. */
    val name: String,
    val platform: FfiDevicePlatform,
    val playing: Boolean,
    /** It is out of reach for a moment. */
    val away: Boolean,
)

internal val AppUiState.elsewhere: Elsewhere?
    get() = controlledDevice?.let {
        Elsewhere(
            it.deviceId, deviceNames().of(it.deviceId, it.name), it.platform, effectivePlayback.isPlaying,
            awayDevice != null,
        )
    }

internal sealed interface PlaceMark {
    /** Bars before the words, which stand still unless it plays. */
    data class Device(val platform: FfiDevicePlatform, val playing: Boolean, val cast: Boolean = false) : PlaceMark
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
    /** The device in [alone]. */
    val name: String = "",
    /** On its way to another device or back. */
    val moving: Boolean = false,
) {
    /** [alone] for less and less room. The name gives way last, and never its number. */
    fun shorter(): Sequence<String> = sequence {
        yield(alone ?: return@sequence)
        yield(line)
        if (name.isEmpty()) return@sequence
        for (longest in LONGEST_NAME downTo SHORTEST_NAME) yield(line.replaceFirst(name, shortName(name, longest)))
    }
}

internal const val LONGEST_NAME = 24
internal const val SHORTEST_NAME = 4

private val NUMBERED = Regex("""(.*\S)( \(\d{1,5}\))""", RegexOption.DOT_MATCHES_ALL)

/** A name that leaves room for what is said about the device. The number behind it is never cut. */
internal fun shortName(name: String, longest: Int = LONGEST_NAME): String {
    val (words, number) = nameAndNumber(name)
    return cut(words, (longest - number.length).coerceAtLeast(2)) + number
}

/** The number has the space before it, and is empty for a name that has none. */
internal fun nameAndNumber(name: String): Pair<String, String> {
    val clean = name.trim()
    return NUMBERED.matchEntire(clean)?.destructured?.toList()?.let { (words, number) -> words to number } ?: (clean to "")
}

private fun cut(name: String, longest: Int): String {
    if (name.codePointCount(0, name.length) <= longest) return name
    return name.substring(0, name.offsetByCodePoints(0, longest - 1)).trimEnd() + "…"
}

/** A device this phone has met since the app started. [label] has its number if others had the name before it. */
data class KnownDevice(val id: String, val label: String)

/** The one list for everything that names a device, with and without a screen. */
internal class KnownDevices {
    private var met = emptyList<FfiKnownDevice>()

    /** In the order in which the phone met them, and who else is there by now. */
    @Synchronized
    fun meet(state: FfiConnectState?, here: String): List<KnownDevice> {
        met = meetDevices(met, state?.devices.orEmpty(), here)
        return met.map { KnownDevice(it.id, if (it.number != null) "${it.name} (${it.number})" else it.name) }
    }

    @Synchronized
    fun forget() {
        met = emptyList()
    }
}

/** The names of the other devices. */
internal class DeviceNames(private val known: List<KnownDevice>) {
    /** [last] is how it was called when it was there. */
    fun of(id: String, last: String): String = known.firstOrNull { it.id == id }?.label ?: last.trim()

    fun short(end: MoveEnd) = shortName(of(end.deviceId, end.name))
}

/** A row never moves under a finger. */
internal fun inOrderOfArrival(known: List<KnownDevice>, devices: List<FfiConnectDevice>) =
    devices.sortedBy { device -> known.indexOfFirst { it.id == device.deviceId }.let { if (it < 0) Int.MAX_VALUE else it } }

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
        val name = open.to?.let(names::short).orEmpty()
        val line = if (open.to != null) res.movesTo(name) else res.getString(R.string.player_devices_moving_here)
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
        return MusicPlace(PlaceMark.Device(platform, playing = false), line, detail, alone = line, name = name, moving = true)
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
        return MusicPlace(PlaceMark.Warning, line, detail, alone, silent)
    }

    private fun thereOrAway(there: Elsewhere): MusicPlace {
        val playing = there.playing && !there.away
        val mark = PlaceMark.Device(there.platform, playing)
        val name = shortName(there.name)
        val line = res.playsThere(name, playing, there.away, hasMusic)
        val detail = if (there.away) R.string.player_devices_tries_again else R.string.player_devices_control_from_here
        return MusicPlace(mark, line, res.getString(detail), alone = line, name = name)
    }
}

internal fun Resources.playsHere(playing: Boolean): String = getString(
    if (playing) R.string.player_devices_playing_this_phone else R.string.player_devices_paused_this_phone,
)

/** "Playing on Kitchen" or "Paused on Kitchen". */
internal fun Resources.playsOn(name: String, playing: Boolean): String =
    getString(if (playing) R.string.player_playing_on else R.string.player_devices_paused_on, name)

/** The same, or that nothing could play there, or that the phone looks for it again. */
internal fun Resources.playsThere(name: String, playing: Boolean, away: Boolean, hasMusic: Boolean = true): String = when {
    away -> getString(R.string.player_connect_reconnecting, name).withThreeDotsOnce()
    hasMusic -> playsOn(name, playing)
    else -> getString(R.string.player_devices_nothing_on, name)
}

internal fun Resources.movesTo(name: String): String =
    getString(R.string.player_devices_moving_to, name).withThreeDotsOnce()

/** A shortened name in front of the three dots of the sentence. */
private fun String.withThreeDotsOnce() = replace("……", "…")

internal fun AppUiState.deviceNames() = DeviceNames(knownDevices)

internal val MediaPlaybackUiState.hasMusic: Boolean get() = currentTrackId != null || queueTrackIds.isNotEmpty()

/** What the player says about the place of its music. */
internal fun AppUiState.musicPlace(
    res: Resources,
    move: DeviceMove?,
): MusicPlace {
    val shown = effectivePlayback
    val speaker = playback.castName
    if (speaker != null && move == null && controlledDeviceId == null) {
        val name = shortName(speaker)
        val line = res.playsThere(name, shown.isPlaying, away = false, hasMusic = shown.hasMusic)
        return MusicPlace(
            PlaceMark.Device(FfiDevicePlatform.ANDROID, shown.isPlaying, cast = true),
            line, res.getString(R.string.player_google_cast), alone = line, name = name,
        )
    }
    return ShownMusic(
        res = res,
        ownName = config.deviceName,
        names = deviceNames(),
        devices = connectState?.devices.orEmpty(),
        elsewhere = elsewhere,
        open = move,
        hasMusic = shown.hasMusic,
        playing = shown.isPlaying || (shown.playWhenReady && shown.isBuffering),
    ).place()
}
