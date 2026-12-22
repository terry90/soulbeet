package org.soulbeet.app.ui.previews

import androidx.compose.runtime.Composable
import androidx.compose.ui.tooling.preview.Preview
import org.soulbeet.app.data.DevicePairingUiState
import org.soulbeet.app.data.NativeOidcUiState
import org.soulbeet.app.data.PlaylistReviewUi
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.ShareCaptureUiState
import org.soulbeet.app.data.SharePreviewTrackUi
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.OnboardingScreen
import org.soulbeet.app.ui.screens.PlaylistImportActions
import org.soulbeet.app.ui.screens.ShareCaptureSheet
import org.soulbeet.app.ui.screens.SleepTimerSheet
import org.soulbeet.media.SleepTimerMode
import org.soulbeet.media.SleepTimerState

@Preview(name = "Onboarding V2 - Midnight Studio", showBackground = true, widthDp = 390, heightDp = 844)
@Composable
fun OnboardingV2Preview() {
    SoulbeetTheme(oledMode = false) {
        OnboardingScreen(
            initialServerUrl = "https://music.example.com",
            isConnecting = false,
            errorMessage = null,
            pairingState = DevicePairingUiState(),
            oidcState = NativeOidcUiState(
                probedServerUrl = "https://music.example.com",
                ssoProviderName = "Pocket ID",
            ),
            onConnectPassword = { _, _, _ -> },
            onConnectToken = { _, _, _ -> },
        )
    }
}

@Preview(name = "Share Capture - Single Track", showBackground = true, widthDp = 390, heightDp = 640)
@Composable
fun ShareCaptureTrackPreview() {
    SoulbeetTheme(oledMode = false) {
        ShareCaptureSheet(
            state = ShareCaptureUiState(
                isOpen = true,
                rawText = "https://open.spotify.com/track/2VEZx7NWsZ1D0eJ4uv5Fym",
                resolved = ResolvedShareUrlUi.Track(
                    platform = "spotify",
                    sourceUrl = "https://open.spotify.com/track/2VEZx7NWsZ1D0eJ4uv5Fym",
                    artist = "Daft Punk",
                    title = "Digital Love",
                    album = "Discovery",
                    durationSecs = 301L,
                ),
            ),
            onDismiss = {},
            onRetry = {},
            onSearchFallback = {},
            onPlayTrackNow = {},
            onAddOwnedTrackToQueue = {},
            onAddTrackToLibrary = {},
            playlistImport = PlaylistImportActions(),
        )
    }
}

@Preview(name = "Share Capture - Playlist", showBackground = true, widthDp = 390, heightDp = 640)
@Composable
fun ShareCapturePlaylistPreview() {
    SoulbeetTheme(oledMode = false) {
        ShareCaptureSheet(
            state = ShareCaptureUiState(
                isOpen = true,
                rawText = "https://music.youtube.com/playlist?list=PL123",
                review = PlaylistReviewUi(
                    ResolvedShareUrlUi.Collection(
                        collectionKind = "playlist",
                        platform = "you_tube_music",
                        sourceUrl = "https://music.youtube.com/playlist?list=PL123",
                        title = "Late Night Tokyo Jazz",
                        tracks = listOf(
                            SharePreviewTrackUi(0, "Ryo Fukui", "Scenery", matchStatus = "in_library"),
                            SharePreviewTrackUi(1, "Casiopea", "Mint Jams", matchStatus = "missing"),
                        ),
                    ),
                ),
            ),
            onDismiss = {},
            onRetry = {},
            onSearchFallback = {},
            onPlayTrackNow = {},
            onAddOwnedTrackToQueue = {},
            onAddTrackToLibrary = {},
            playlistImport = PlaylistImportActions(),
        )
    }
}

@Preview(name = "Sleep Timer Sheet - Active", showBackground = true, widthDp = 390, heightDp = 640)
@Composable
fun SleepTimerSheetPreview() {
    SoulbeetTheme(oledMode = false) {
        SleepTimerSheet(
            sleepTimer = SleepTimerState(
                mode = SleepTimerMode.DURATION,
                remainingSeconds = 862L,
            ),
            onDismiss = {},
            onSelectMinutes = {},
            onSelectEndOfTrack = {},
            onExtendMinutes = {},
            onCancelTimer = {},
        )
    }
}
