package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.ui.text.AnnotatedString
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AlbumDeletionUi
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.AlbumDeleteGuardSheet
import org.soulbeet.app.ui.screens.ContainerDetailSheet
import org.soulbeet.core.FfiPinTarget

/** An album or playlist whose menu or question is open while the phone is turned to its side and back. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class TurnedAlbumMenuTest {
    /** Shows its content again after every turn, as the app does. */
    class Page : ComponentActivity() {
        override fun onCreate(savedInstanceState: Bundle?) {
            super.onCreate(savedInstanceState)
            setContent { SoulbeetTheme { shown() } }
        }
    }

    @get:Rule val compose = createEmptyComposeRule()

    private val done = mutableListOf<String>()
    private val deletion = mutableStateOf<AlbumDeletionUi?>(null)
    private val album = ContainerDetailUi(
        id = "al-1", kind = ContainerKind.ALBUM, title = "Night Garden", subtitle = "Hollow Pines · 2016",
        artist = "Hollow Pines", coverArtId = null, pinTarget = FfiPinTarget.Album("al-1"), isPinned = false,
        tracks = List(12) { buildFallbackFfiTrack("s$it", "Song $it", "Hollow Pines", "Night Garden", null, 252000uL) },
    )
    private val playlist = album.copy(
        id = "pl-1", kind = ContainerKind.USER_PLAYLIST, title = "Slow Evenings", artist = "",
        pinTarget = FfiPinTarget.Playlist("pl-1"),
    )
    private val found = AlbumDeleteGuardPreviewUi(
        albumId = "al-1", albumName = "Night Garden", artist = "Hollow Pines", totalTracks = 12, deletableTracks = 12,
        pendingDiscoveryTracks = 0, protectedTracks = 0, hardBlockedTracks = 0, deletableBytes = 108_000_000L,
        otherListeners = emptyList(), ownPlaylists = emptyList(), blockReasons = emptyList(),
    )

    @Before
    fun setUp() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(app.packageManager).addActivityIfNotPresent(ComponentName(app, Page::class.java))
        Settings.Global.putFloat(app.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f)
    }

    private fun named(name: String) = compose.onNode(hasClickAction() and (hasText(name) or hasContentDescription(name)))

    @Composable
    private fun Detail(detail: ContainerDetailUi) = ContainerDetailSheet(
        detail = detail, state = AppUiState(), artAuthority = "test.art", onDismiss = { done += "leave" },
        onPlayAll = {}, onShuffleAll = {}, onPlayIndex = {}, onTogglePin = {}, onStarTrack = {}, onAddToPlaylist = {},
        onShareTrack = {}, onShareAlbum = { done += "share" }, onRemoveFromPlaylist = {}, onRemoveFromLibrary = {},
        onRenamePlaylist = { name, _ -> done += name }, onDeleteAlbum = { done += "delete" },
        onDeletePlaylist = { done += "delete"; false }, onAddAllToQueue = { done += "queue" },
    )

    /** Upright, on the side and upright again, with normal and with doubled text. */
    private fun turning(
        content: @Composable () -> Unit, open: () -> Unit, check: () -> Unit, after: () -> Unit = {},
        settle: () -> Unit = compose::waitForIdle,
    ) {
        shown = content
        for (text in listOf(1f, 2f)) {
            RuntimeEnvironment.setQualifiers("+w390dp-h844dp-port")
            RuntimeEnvironment.setFontScale(text)
            done.clear()
            ActivityScenario.launch(Page::class.java).use { page ->
                settle()
                open()
                for (side in listOf(null, "+w844dp-h390dp-land", "+w390dp-h844dp-port")) {
                    if (side != null) {
                        RuntimeEnvironment.setQualifiers(side)
                        page.recreate()
                    }
                    settle()
                    check()
                    assertEquals("$side at $text", emptyList<String>(), done)
                }
                after()
            }
        }
    }

    @Test
    fun theMenuOfAnAlbumStaysOpen() = turning(
        content = { Detail(album) },
        open = { named("Album actions").performClick() },
        check = {
            for (entry in listOf("Add to Queue", "Add to Playlist", "Share Album", "Editions", "Delete Album")) {
                named(entry).assertExists()
            }
        },
        after = {
            named("Share Album").performClick()
            compose.runOnIdle { assertEquals(listOf("share"), done) }
            named("Delete Album").assertDoesNotExist()
        },
    )

    @Test
    fun aDeletionOffersNothingBeforeTheAnswerAndIsNeverConfirmedByATurn() {
        val asked = AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines")
        val content: @Composable () -> Unit = {
            Detail(album)
            deletion.value?.let { AlbumDeleteGuardSheet(it, { done += "leave" }, { done += "delete" }) }
        }
        turning(content, open = { deletion.value = asked }, check = {
            named("Cancel").assertIsDisplayed().assertIsEnabled()
            named("Delete Album").assertDoesNotExist()
        })
        turning(content, open = { deletion.value = asked.copy(preview = found) }, check = {
            named("Cancel").assertIsDisplayed().assertIsEnabled()
            named("Delete Album").assertIsDisplayed().assertIsEnabled()
        })
        turning(content, open = { deletion.value = asked.copy(preview = found, busy = true) }, check = {
            named("Close").assertIsDisplayed().assertIsEnabled()
            named("Deleting...").assertIsDisplayed().assertIsNotEnabled()
        })
    }

    @Test
    fun theQuestionBeforeAPlaylistIsDeletedStaysOpen() = turning(
        content = { Detail(playlist) },
        open = {
            named("Playlist actions").performClick()
            named("Delete Playlist").performClick()
        },
        check = {
            named("Cancel").assertIsDisplayed()
            named("Delete").assertIsDisplayed()
        },
        after = {
            named("Cancel").performClick()
            named("Delete").assertDoesNotExist()
            assertEquals(emptyList<String>(), done)
        },
    )

    @Test
    fun theNewNameOfAPlaylistStays() {
        compose.mainClock.autoAdvance = false
        fun fields() = nodesNow().mapNotNull { it.config.getOrNull(SemanticsProperties.EditableText)?.text }
        turning(
            content = { Detail(playlist) },
            open = {
                named("Playlist actions").performClick()
                compose.passFrames()
                named("Rename / Edit").performClick()
                compose.passFrames()
                assertEquals(listOf("Slow Evenings", ""), fields())
                nodesNow().first { SemanticsActions.SetText in it.config }
                    .config[SemanticsActions.SetText].action!!.invoke(AnnotatedString("Late Hours"))
            },
            check = { assertEquals(listOf("Late Hours", ""), fields()) },
            after = {
                pressInDialog("Save")
                assertEquals(listOf("Late Hours"), done)
            },
            settle = compose::passFrames,
        )
    }

    private companion object {
        var shown: @Composable () -> Unit = {}
    }
}
