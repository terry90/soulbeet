package org.soulbeet.app

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.soulbeet.media.MediaPlaybackUiState

/** What the controlled device plays, and its buttons, for a place outside the screens of the app. */
internal class ControlledPlayer(
    val playback: MediaPlaybackUiState,
    val togglePlayPause: () -> Unit,
    val next: () -> Unit,
    val decide: (DecisionSong, SongDecision) -> Unit,
) {
    companion object {
        private val _current = MutableStateFlow<ControlledPlayer?>(null)

        /** Null while this phone plays for itself. */
        val current: StateFlow<ControlledPlayer?> = _current.asStateFlow()

        fun show(player: ControlledPlayer?) {
            _current.value = player
        }
    }
}
