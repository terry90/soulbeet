package org.soulbeet.app.ui

import android.provider.Settings
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.text.TextLayoutResult
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AlbumDeletionUi
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.ManualSourcePickerUiState
import org.soulbeet.app.MixDetailUi
import org.soulbeet.app.NotificationsInboxUiState
import org.soulbeet.app.ShareSheetUiState
import org.soulbeet.app.ShareTarget
import org.soulbeet.app.SongRemovalUi
import org.soulbeet.app.UiNotice
import org.soulbeet.app.buildFallbackFfiTrack
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.ListenerProtectionUi
import org.soulbeet.app.data.ManualSourceGroupUi
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.AlbumDeleteGuardSheet
import org.soulbeet.app.ui.components.MultiListenerGuardSheet
import org.soulbeet.app.ui.screens.ContainerDetailSheet
import org.soulbeet.app.ui.screens.ManualSourcePickerSheet
import org.soulbeet.app.ui.screens.MixDetailSheet
import org.soulbeet.app.ui.screens.NotificationsInboxSheet
import org.soulbeet.app.ui.screens.ShareBottomSheet
import org.soulbeet.core.FfiAcquireChoiceCandidate
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.core.FfiShareTrackEntry
import org.soulbeet.core.FfiShareTracksResponse
import org.soulbeet.core.FfiUserNotification

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w560dp-h320dp-xhdpi")
class SheetScrollingTest {
    @get:Rule val compose = createComposeRule()

    private val actions = mutableListOf<String>()

    private fun show(content: @Composable () -> Unit) {
        RuntimeEnvironment.setFontScale(1.5f)
        compose.setContent { SoulbeetTheme { content() } }
        compose.waitForIdle()
    }

    private fun tap(text: String, expected: String) {
        val node = compose.onNodeWithText(text).assertIsDisplayed()
        assertEquals(node.getUnclippedBoundsInRoot(), node.getBoundsInRoot())
        node.performTouchInput { click() }
        compose.runOnIdle { assertEquals(listOf(expected), actions) }
    }

    private fun scrollTo(text: String) {
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(text))
    }

    private fun assertSingleLine(label: String) {
        val layouts = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(label, useUnmergedTree = true)
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        val text = layouts.single()
        assertEquals(label, 1, text.lineCount)
        val wants = text.multiParagraph.maxIntrinsicWidth
        assertTrue("$label: $wants in ${text.size}", wants <= text.size.width + 1f && !text.isLineEllipsized(0))
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
    fun aLongListOfProtectedListenersStillAllowsCancellation() {
        val preview = DeleteGuardPreviewUi(
            songId = "1", trackTitle = "Glass Atlas", trackArtist = "Static Harbor",
            isPendingDiscovery = false, discoveryTrackId = null, canDelete = false, soleOwner = false,
            otherListeners = List(16) { ListenerProtectionUi("other_listener_playlist", "Listener $it") },
            ownPlaylists = emptyList(), blockReason = null,
        )
        show {
            MultiListenerGuardSheet(
                removal = SongRemovalUi("1", "Glass Atlas", "Static Harbor", preview),
                onDismiss = { actions += "cancel" },
                onConfirm = { actions += "remove" },
            )
        }
        compose.onNodeWithText("Listener 15").performScrollTo().assertIsDisplayed()
        val cancel = compose.onNodeWithText("Cancel").assertIsDisplayed()
        val confirm = compose.onNodeWithText("Hide from my mixes").assertIsDisplayed()
        assertEquals(confirm.getUnclippedBoundsInRoot(), confirm.getBoundsInRoot())
        assertTrue(confirm.getBoundsInRoot().bottom <= cancel.getBoundsInRoot().top)
        assertSingleLine("Hide from my mixes")
        compose.onNodeWithText("1 star", substring = true).performScrollTo().assertIsDisplayed()
        tap("Cancel", "cancel")
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h560dp-xhdpi")
    fun hidingAnAlbumExplainsEveryRatingAndNeverSaysDeleting() {
        val busy = mutableStateOf(false)
        val album = AlbumDeleteGuardPreviewUi(
            albumId = "album", albumName = "Night Garden", artist = "Hollow Pines",
            totalTracks = 4, deletableTracks = 0, pendingDiscoveryTracks = 0,
            protectedTracks = 3, hardBlockedTracks = 1, deletableBytes = 0L,
            otherListeners = listOf(ListenerProtectionUi("other_listener_playlist", "Alex")),
            ownPlaylists = emptyList(), blockReasons = emptyList(),
        )
        show {
            AlbumDeleteGuardSheet(
                deletion = AlbumDeletionUi(album.albumId, album.albumName, album.artist, album),
                busy = busy.value, onDismiss = { actions += "cancel" },
                onConfirm = {
                    actions += "hide"
                    busy.value = true
                },
            )
        }
        compose.onNodeWithText("all 4 songs", substring = true).assertIsDisplayed()
        compose.onNodeWithText("skipped", substring = true).assertDoesNotExist()
        assertSingleLine("Hide from my mixes")
        tap("Hide from my mixes", "hide")
        compose.onNodeWithText("Applying...").assertIsDisplayed()
        compose.onNodeWithText("Deleting...").assertDoesNotExist()
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h400dp-xhdpi")
    fun aBlockReasonDoesNotReplaceTheExplanationOfHiding() {
        val preview = DeleteGuardPreviewUi(
            songId = "1", trackTitle = "Glass Atlas", trackArtist = "Static Harbor",
            isPendingDiscovery = false, discoveryTrackId = null, canDelete = false, soleOwner = false,
            otherListeners = emptyList(), ownPlaylists = emptyList(), blockReason = "Offline",
        )
        show {
            MultiListenerGuardSheet(
                SongRemovalUi("1", "Glass Atlas", "Static Harbor", preview),
                onDismiss = { actions += "cancel" }, onConfirm = { actions += "hide" },
            )
        }
        compose.onNodeWithText("Offline").assertIsDisplayed()
        compose.onNodeWithText("1 Stern", substring = true).assertExists()
        assertSingleLine("Aus Mixen ausblenden")
        tap("Aus Mixen ausblenden", "hide")
    }

    @Test
    fun swipingTheSeasonalMixHeaderReachesTheLastTrack() {
        // The animated sleeve runs a frame loop until the sheet closes.
        Settings.Global.putFloat(
            RuntimeEnvironment.getApplication().contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f,
        )
        val mix = ContextualMixUi(
            slug = "christmas", kind = "seasonal", i18nKey = "", title = "Christmas Mix",
            subtitle = "Christmas favorites and festive classics, blended to your taste.",
            countryCode = "US", localPct = 45, ownedPct = 90, offlinePriority = false,
            excludeFromCoreTaste = false, steering = CultureSteeringOption.BALANCED,
            activeFrom = null, activeUntil = null, expiresAt = null, navidromePlaylistId = null,
            trackCount = 3, targetTracks = 3,
        )
        val detail = MixDetailUi(
            mix = mix, isLoading = false,
            tracks = List(3) { buildFallbackFfiTrack("$it", "Song $it", "Hollow Pines", "Night Garden", null, 252000uL) },
        )
        show {
            MixDetailSheet(
                detail = detail, state = AppUiState(), artAuthority = "test.art", onDismiss = {},
                onPlayAll = {}, onShuffle = {}, onPlayIndex = { actions += "$it" }, onSteer = {},
                onTogglePin = { _, _ -> }, onStarTrack = {}, onAddToPlaylist = {}, onShareTrack = {},
            )
        }
        val list = compose.onNode(hasScrollToIndexAction())
        repeat(3) { list.performTouchInput { swipeUp() } }
        tap("Song 2", "2")
    }

    @Test
    fun longPlaylistHeaderCannotConsumeTheTrackList() {
        val playlist = ContainerDetailUi(
            id = "mix", kind = ContainerKind.USER_PLAYLIST, title = "Road trip",
            subtitle = "20 songs", comment = "A soundtrack for the long drive from the coast to the mountains.",
            coverArtId = null, pinTarget = null, isPinned = false,
            tracks = List(20) { buildFallbackFfiTrack("$it", "Song $it", "Hollow Pines", "Night Garden", null, 252000uL) },
        )
        val current = mutableStateOf(playlist)
        show {
            ContainerDetailSheet(
                detail = current.value, state = AppUiState(), artAuthority = "test.art", onDismiss = {},
                onPlayAll = {}, onPlayIndex = { actions += "$it" }, onTogglePin = {}, onStarTrack = {},
                onAddToPlaylist = {}, onShareTrack = {}, onShareAlbum = {}, onRemoveFromPlaylist = {},
                onRemoveFromLibrary = {}, onRenamePlaylist = { _, _ -> }, onDeletePlaylist = { false },
            )
        }
        scrollTo("Song 19")
        tap("Song 19", "19")
        compose.runOnIdle {
            current.value = playlist.copy(id = "album", kind = ContainerKind.ALBUM, title = "Night Garden")
        }
        compose.onNodeWithText("Night Garden").assertIsDisplayed()
    }

    @Test
    fun shareActionIsReachableAfterSelectingTheLastListener() {
        val initial = ShareSheetUiState(
            target = ShareTarget.Track("1", "Glass Atlas", "Static Harbor", "Night Garden"),
            recipients = List(12) { FfiShareRecipient("id$it", "Listener $it", 0u, 1u) },
            isLoadingRecipients = false,
        )
        val share = mutableStateOf(initial)
        show {
            ShareBottomSheet(
                shareState = share.value, notice = null, onDismissNotice = {}, onDismiss = {},
                onRetryLoadRecipients = {}, onSelectAllRecipients = {}, onClearRecipients = {},
                onToggleRecipient = { share.value = initial.copy(selectedRecipientIds = setOf(it)) },
                onSubmitShare = { actions += share.value.selectedRecipientIds },
            )
        }
        scrollTo("Listener 11")
        compose.onNodeWithText("Listener 11").performTouchInput { click() }
        tap("Share with 1 user", "id11")
        compose.runOnIdle {
            share.value = initial.copy(
                result = FfiShareTracksResponse(
                    batchId = "batch", dryRun = false, sharedCount = 1uL, alreadyInLibraryCount = 0uL,
                    failedCount = 0uL, scanStatus = null,
                    entries = listOf(
                        FfiShareTrackEntry(
                            "1", "Glass Atlas", "Static Harbor", "Night Garden", "id11", "Listener 11",
                            "shared", null, null, null, null, emptyList(),
                        ),
                    ),
                ),
            )
        }
        compose.onNodeWithText("Shared successfully").assertIsDisplayed()
        scrollTo("Listener 11")
        compose.onNodeWithText("Done").assertIsDisplayed()
    }

    @Test
    fun failureOnLastSourceShowsTheErrorAndRetryAction() {
        val initial = ManualSourcePickerUiState(
            targetKey = "1", isAlbum = true, title = "Night Garden", artist = "Hollow Pines",
            searchId = "s", reasonMessage = "Choose a recording.",
            selectableGroups = List(12) {
                ManualSourceGroupUi("s", "local", "$it", "Recording $it", null, null, 1, null, 0L, "FLAC", 0.0, emptyList())
            },
        )
        val picker = mutableStateOf(initial)
        val message = "Could not queue this recording."
        show {
            ManualSourcePickerSheet(
                picker = picker.value, onDismiss = {},
                onSelectGroup = { picker.value = initial.copy(error = message) },
                onRetrySearch = { actions += "retry" },
            )
        }
        scrollTo("Recording 11")
        compose.onNodeWithText("Recording 11").performTouchInput { click() }
        compose.onNodeWithText(message).assertIsDisplayed()
        tap("Search Again", "retry")
    }

    @Test
    fun retryAfterPreviousMatchesCanBeTapped() {
        val picker = ManualSourcePickerUiState(
            targetKey = "1", isAlbum = true, title = "Night Garden", artist = "Hollow Pines",
            searchId = "s", reasonMessage = "No matching recordings were found for this album.",
            previewCandidates = List(10) {
                FfiAcquireChoiceCandidate("local", "$it", "Recording $it", null, null, 1u, null, 0uL, "FLAC", 0.0, emptyList())
            },
        )
        show {
            ManualSourcePickerSheet(
                picker = picker, onDismiss = {}, onSelectGroup = {}, onRetrySearch = { actions += "retry" },
            )
        }
        scrollTo("Search Sources Again")
        tap("Search Sources Again", "retry")
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h560dp-xhdpi")
    fun lastNotificationCanBeOpenedWhileAConfirmationIsVisible() {
        val message = "Added to queue"
        val inbox = NotificationsInboxUiState(
            items = List(12) {
                FfiUserNotification("$it", "share", "Song $it", "Shared by Jo", null, "2026-03-05T13:30:00Z", null)
            },
        )
        show {
            NotificationsInboxSheet(
                inboxState = inbox, unreadCount = 0, artAuthority = "test.art", notice = UiNotice(message, isConfirmation = true),
                onDismissNotice = {}, onDismiss = {}, onRefresh = {}, onMarkAllRead = {},
                onOpenNotification = { actions += it.id }, onDismissNotification = {},
            )
        }
        compose.focusSheet()
        scrollTo("Song 11")
        compose.onNodeWithText(message).assertIsDisplayed()
        compose.assertNoticeAbove(compose.onNodeWithText("Song 11"))
        tap("Song 11", "11")
    }
}
