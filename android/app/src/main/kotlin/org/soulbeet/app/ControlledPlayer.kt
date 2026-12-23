package org.soulbeet.app

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.soulbeet.media.MediaPlaybackUiState

/** What the controlled device plays, and its buttons, for a place outside the screens of the app. */
internal class ControlledPlayer(
    val deviceId: String,
    /** Its `sourceLabel` is the name of the device. */
    val playback: MediaPlaybackUiState,
    val togglePlayPause: suspend () -> Unit,
    val next: suspend () -> Unit,
    val decide: suspend (DecisionSong, SongDecision) -> Unit,
) {
    companion object {
        private val _current = MutableStateFlow<ControlledPlayer?>(null)

        /** Null while this phone plays for itself. [ControlledDevice] keeps it, also without a screen. */
        val current: StateFlow<ControlledPlayer?> = _current.asStateFlow()

        fun show(player: ControlledPlayer?) {
            _current.value = player
        }

        private val _notReached = MutableStateFlow(false)

        /** The last press on the widget did not arrive. True until the device is heard or a press works. */
        val notReached: StateFlow<Boolean> = _notReached.asStateFlow()

        fun showNotReached(value: Boolean) {
            _notReached.value = value
        }
    }
}
