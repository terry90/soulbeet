package org.soulbeet.app.tv

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.PlaybackOrigin
import org.soulbeet.app.R
import org.soulbeet.app.buildPlaybackSnapshotFromState
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.media.MediaPlaybackUiState
import java.io.File

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w960dp-h540dp-land-xhdpi")
@OptIn(ExperimentalTestApi::class, ExperimentalComposeUiApi::class)
class TvHomeComposeTest {
    @get:Rule val compose = createComposeRule()

    private val track = MediaPlaybackUiState(
        currentTrackId = "song", title = "Paper Lanterns", artist = "Static Harbor",
        durationMs = 274_000L, positionMs = 104_000L, isPlaying = true,
    )
    private val phone = TvHandoff(
        "phone", "Pixel",
        buildPlaybackSnapshotFromState(track, 104_000L, emptyList(), 0.7f, false, false, FfiConnectRepeatMode.OFF),
    )
    private val playback = mutableStateOf(MediaPlaybackUiState())
    private val remote = mutableStateOf<TvHandoff?>(null)
    private val playlists = mutableStateOf(List(30) { TvCard("p$it", "Playlist $it", null, null) })
    private val mixes = mutableStateOf(List(18) { TvCard("m$it", "Mix $it", null, null) })
    private val expired = mutableStateOf(false)
    private val browsing = mutableStateOf(true)
    private val interacted = mutableStateOf(false)
    private val actions = mutableListOf<String>()

    private fun showHome(origin: PlaybackOrigin = PlaybackOrigin.UnknownExternal) {
        compose.setContent {
            val holder = rememberSaveableStateHolder()
            val input = LocalInputModeManager.current
            LaunchedEffect(Unit) { input.requestInputMode(InputMode.Keyboard) }
            SoulbeetTheme {
                rootView = LocalView.current
                if (browsing.value) holder.SaveableStateProvider("home") {
                    Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) {
                        TvHome(
                            AppUiState(isBooting = false, playback = playback.value, playbackOrigin = origin, needsSignIn = expired.value),
                            playlists.value, mixes.value, remote.value,
                            interacted = interacted.value,
                            onInteract = { interacted.value = true },
                            onTransfer = { actions += "transfer" },
                            onNowPlaying = { actions += "player" },
                            onPlay = { actions += it.id },
                            onRetry = { actions += "retry" },
                            onSignIn = { actions += "sign in" },
                        )
                        TvHeader("Living Room TV", onDisconnect = {})
                    }
                }
            }
        }
        compose.waitForIdle()
    }

    private lateinit var rootView: View

    private fun captureIfRequested(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        compose.waitForIdle()
        val picture = Bitmap.createBitmap(rootView.width, rootView.height, Bitmap.Config.ARGB_8888)
        rootView.draw(Canvas(picture))
        File(dir).mkdirs()
        File(dir, "$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun press(label: String, key: Key) {
        compose.onNodeWithText(label).assertIsDisplayed().assertIsFocused().performKeyInput {
            pressKey(key)
        }
    }

    @Test
    fun expiredSessionStillLetsTheRemoteReachThePlayerAndSignIn() {
        playback.value = track
        expired.value = true
        showHome()
        captureIfRequested("android-tv-sign-in")
        press("Now Playing", Key.DirectionCenter)
        press("Now Playing", Key.DirectionDown)
        press("Sign In", Key.DirectionCenter)
        compose.runOnIdle { assertEquals(listOf("player", "sign in"), actions) }
    }

    @Test
    fun expiredSessionOffersSignInInsteadOfRetryWhenTheLibraryIsEmpty() {
        playlists.value = emptyList()
        mixes.value = emptyList()
        expired.value = true
        showHome()
        captureIfRequested("android-tv-sign-in-empty")
        press("Sign In", Key.DirectionCenter)
        compose.runOnIdle { assertEquals(listOf("sign in"), actions) }
    }

    @Test
    @Config(qualifiers = "de-w640dp-h360dp-land-mdpi")
    fun expiredSessionLeavesBothShelvesAndThePlayerVisibleAtLargeText() {
        RuntimeEnvironment.setFontScale(1.5f)
        playback.value = track
        expired.value = true
        showHome()
        captureIfRequested("android-tv-sign-in-de")
        val app = RuntimeEnvironment.getApplication()
        for (text in listOf(
            app.getString(R.string.android_onboarding_sign_in), app.getString(R.string.android_tv_now_playing),
            "Playlist 0", "Mix 0",
        )) {
            val bounds = compose.onNodeWithText(text).assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("$text is clipped at $bounds", bounds.top >= 0.dp && bounds.bottom <= 360.dp)
        }
    }

    @Test
    fun firstOkTransfersOnlyWhenRequestedAndRightGoesToPlaylists() {
        remote.value = phone
        showHome()
        assertTrue(actions.isEmpty())
        press("Play on this TV", Key.DirectionCenter)
        press("Play on this TV", Key.DirectionRight)
        press("Playlist 0", Key.DirectionDown)
        press("Mix 0", Key.DirectionCenter)
        compose.runOnIdle { assertEquals(listOf("transfer", "m0"), actions) }
    }

    @Test
    fun reselectingThePlayingPlaylistOpensThePlayerWithoutRestartingIt() {
        playback.value = track
        mixes.value = listOf(TvCard("drive", "Drive Mix", null, "drive"))
        showHome(PlaybackOrigin.Playlist("p0", sleeveSlug = "drive"))
        press("Now Playing", Key.DirectionRight)
        press("Playlist 0", Key.DirectionCenter)
        press("Playlist 0", Key.DirectionDown)
        press("Drive Mix", Key.DirectionCenter)
        compose.runOnIdle { assertEquals(listOf("player", "drive"), actions) }
    }

    @Test
    fun controlsFromThePhoneKeepFocusOnTheChosenCard() {
        showHome()
        val load = TvConnectEvent("Pixel", TvConnectAction.LOAD_QUEUE, started = true)
        assertTrue(load.opensPlayer(interacted.value, transferring = false))
        press("Playlist 0", Key.DirectionRight)
        assertFalse(load.opensPlayer(interacted.value, transferring = false))
        val handoff = load.copy(action = TvConnectAction.TRANSFER)
        assertFalse(handoff.opensPlayer(interacted.value, transferring = false))
        assertTrue(handoff.opensPlayer(interacted.value, transferring = true))
        compose.runOnIdle { remote.value = phone }
        press("Playlist 1", Key.DirectionLeft)
        compose.runOnIdle {
            remote.value = null
            playback.value = track
        }
        press("Playlist 0", Key.DirectionLeft)
        press("Now Playing", Key.DirectionCenter)
        compose.runOnIdle { assertEquals(listOf("player"), actions) }
    }

    @Test
    fun backFromPlayerRestoresTheCardAfterReorderingAndChangingShelfWidth() {
        showHome()
        repeat(8) { press("Playlist $it", Key.DirectionRight) }
        press("Playlist 8", Key.DirectionCenter)
        compose.runOnIdle { browsing.value = false }
        compose.runOnIdle {
            playlists.value = playlists.value.reversed()
            playback.value = track
            browsing.value = true
        }
        press("Playlist 8", Key.DirectionCenter)
        compose.runOnIdle { assertEquals(listOf("p8", "p8"), actions) }
    }

    @Test
    fun favoritesAreTheFirstCardAndOpenThePlayerWhileTheyPlay() {
        playlists.value = listOf(TvCard(FAVORITES_CARD, "Favorites", null, null)) + playlists.value
        showHome()
        captureIfRequested("android-tv-favorites")
        press("Favorites", Key.DirectionCenter)
        // Queues saved by an older version carry the old name.
        compose.runOnIdle { playback.value = track.copy(sourceLabel = "Starred") }
        press("Favorites", Key.DirectionCenter)
        captureIfRequested("android-tv-favorites-playing")
        press("Favorites", Key.DirectionRight)
        compose.onNodeWithText("Playlist 0").assertIsFocused()
        // Taking the last heart off removes the card and leaves the focus where it is.
        compose.runOnIdle { playlists.value = playlists.value.drop(1) }
        compose.onNodeWithText("Playlist 0").assertIsFocused()
        compose.runOnIdle { assertEquals(listOf(FAVORITES_CARD, "player"), actions) }
    }

    @Test
    fun aCardThatGoesUnderTheFocusGivesItToTheFirstOneWhereverTheRowStands() {
        val favorites = TvCard(FAVORITES_CARD, "Favorites", null, null)
        playlists.value = listOf(favorites) + playlists.value
        showHome()
        press("Favorites", Key.DirectionLeft)
        // The last favorite was taken off on the phone.
        compose.runOnIdle { playlists.value = playlists.value - favorites }
        repeat(8) { press("Playlist $it", Key.DirectionRight) }
        compose.onNodeWithText("Playlist 8").assertIsFocused()
        compose.runOnIdle { playlists.value = playlists.value.filter { it.id != "p8" } }
        press("Playlist 0", Key.DirectionCenter)
        compose.runOnIdle { playlists.value = emptyList() }
        press("Mix 0", Key.DirectionCenter)
        compose.runOnIdle { mixes.value = emptyList() }
        press("Retry", Key.DirectionCenter)
        compose.runOnIdle { assertEquals(listOf("p0", "m0", "retry"), actions) }
    }

    @Test
    fun emptyRowsDisappearAndRetryGivesFocusToTheFirstNewItem() {
        playlists.value = emptyList()
        mixes.value = emptyList()
        showHome()
        press("Retry", Key.DirectionCenter)
        compose.runOnIdle { mixes.value = listOf(TvCard("fresh", "Fresh Picks", null, "weekly_radar")) }
        press("Fresh Picks", Key.DirectionCenter)
        compose.runOnIdle { assertEquals(listOf("retry", "fresh"), actions) }
    }

    @Test
    @Config(qualifiers = "de-w960dp-h540dp-land-mdpi")
    fun theCardOnlySaysWhereItPlays() {
        remote.value = phone.copy(deviceName = "Samsung Internet on Android")
        playback.value = track.copy(currentTrackId = "own", title = "Quiet Antenna", isPlaying = false)
        showHome()
        compose.onNodeWithText("Läuft auf Samsung Internet on Android").assertIsDisplayed()
        compose.onNodeWithText("Quiet Antenna", substring = true).assertDoesNotExist()
    }

    @Test
    @Config(qualifiers = "en-w640dp-h360dp-land-mdpi")
    fun largeTextAndLongNamesKeepTransferAndBothShelvesVisible() {
        RuntimeEnvironment.setFontScale(1.5f)
        remote.value = phone.copy(deviceName = "Long device name ".repeat(10))
        showHome()
        for (text in listOf("Play on this TV", "Playlist 0", "Mix 0")) {
            val bounds = compose.onNodeWithText(text).assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("$text is clipped at $bounds", bounds.top >= 0.dp && bounds.bottom <= 360.dp)
        }
    }
}
