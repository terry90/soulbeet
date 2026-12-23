package org.soulbeet.app.ui

import android.content.ComponentName
import android.content.res.Configuration
import android.graphics.Insets
import android.provider.Settings
import android.view.WindowInsets
import android.view.inspector.WindowInspector
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isOff
import androidx.compose.ui.test.isOn
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.lifecycle.ViewModelProvider
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.ExternalResource
import org.junit.rules.RuleChain
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.AlbumDeletionUi
import org.soulbeet.app.AlbumEditionsUi
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.DiscoveryMixState
import org.soulbeet.app.FakeSourcePick
import org.soulbeet.app.Inbox
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.MainActivity
import org.soulbeet.app.MoveEnd
import org.soulbeet.app.MoveQuestion
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.MixDetailUi
import org.soulbeet.app.PlaylistAddition
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.RemoteArtistDetailUi
import org.soulbeet.app.SaveQueueUi
import org.soulbeet.app.ShareHistoryUiState
import org.soulbeet.app.ShareInboxUi
import org.soulbeet.app.ShareSheetUiState
import org.soulbeet.app.ShareTarget
import org.soulbeet.app.SharedBatchUiState
import org.soulbeet.app.SongRemovalUi
import org.soulbeet.app.SourcePickFor
import org.soulbeet.app.SourcePickUi
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.AlbumEditionUi
import org.soulbeet.app.data.CommitPlaylistImportResult
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.DevicePairingUiState
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.FailedSignIn
import org.soulbeet.app.data.ImportOutcomeStatus
import org.soulbeet.app.data.ImportOutcomeUi
import org.soulbeet.app.data.ImportRefusal
import org.soulbeet.app.data.KeptImportUi
import org.soulbeet.app.data.LinkDeviceState
import org.soulbeet.app.data.LinkDeviceView
import org.soulbeet.app.data.LibraryImportsUiState
import org.soulbeet.app.data.LinkPhase
import org.soulbeet.app.data.ListenerProtectionUi
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.MatchPickerUiState
import org.soulbeet.app.data.NotSaved
import org.soulbeet.app.data.OfflineQuestion
import org.soulbeet.app.data.PairingCode
import org.soulbeet.app.data.ParsedPairingUri
import org.soulbeet.app.data.PlaylistReviewUi
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.ReviewStage
import org.soulbeet.app.data.ShareCaptureUiState
import org.soulbeet.app.data.SharePreviewTrackUi
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.data.SignInPlace
import org.soulbeet.app.data.SimilarLibraryTrackUi
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.TrackSoundProfileUi
import org.soulbeet.app.data.TrackSoundSeedUi
import org.soulbeet.app.data.UserCultureProfileUi
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.driftwoodCodes
import org.soulbeet.app.importCard
import org.soulbeet.app.importSong
import org.soulbeet.app.matches
import org.soulbeet.app.openSongs
import org.soulbeet.app.pickView
import org.soulbeet.app.queueState
import org.soulbeet.app.queueTrack
import org.soulbeet.app.remoteSnapshot
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDiscoveryMix
import org.soulbeet.core.FfiDiscoveryMixSettings
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiRemoteArtistDetail
import org.soulbeet.core.FfiShareBatchDetail
import org.soulbeet.core.FfiShareBatchTrack
import org.soulbeet.core.FfiShareBatchTrackStatus
import org.soulbeet.core.FfiShareHistoryEntry
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.media.SoulbeetMediaLibraryService

private const val TYPED = "Low tide"

/** Not the one an empty field shows as an example. */
private const val ADDRESS = "https://beets.example.net"
private const val PHONE = "en-w390dp-h844dp-port-xhdpi"
private const val SIDEWAYS = "en-w844dp-h390dp-land-xhdpi"
private const val TV = "en-w960dp-h540dp-land-television-xhdpi"

/** A sheet or dialog of the app: how it is opened, with what is typed into it. */
internal class Opened(val name: String, val isTv: Boolean = false, val open: TurnedPhoneTest.() -> Unit) {
    override fun toString() = name
}

/**
 * Turning the phone, another language and a return from the background build the activity again.
 * Whatever was open stays open with what was typed, and nothing ends the app.
 */
@RunWith(ParameterizedRobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = PHONE)
internal class TurnedPhoneTest(private val opened: Opened, private val text: Float) {
    private val compose = createAndroidComposeRule<MainActivity>()

    @get:Rule
    val rules: RuleChain = RuleChain.outerRule(object : ExternalResource() {
        override fun before() {
            val app = RuntimeEnvironment.getApplication()
            configure(if (opened.isTv) TV else PHONE)
            InstrumentationRegistry.getInstrumentation().setInTouchMode(!opened.isTv)
            Settings.Global.putFloat(app.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f)
            // No player answers here.
            shadowOf(app).declareComponentUnbindable(ComponentName(app, SoulbeetMediaLibraryService::class.java))
        }
    }).around(compose)

    private val model get() = ViewModelProvider(compose.activity)[MainViewModel::class.java]
    private val stays = mutableListOf<SemanticsMatcher>()
    private val asked = mutableListOf<SemanticsMatcher>()

    @Suppress("UNCHECKED_CAST")
    private fun <T> flow(owner: Any, name: String) = member(owner, name) as MutableStateFlow<T>

    private fun member(owner: Any, name: String): Any =
        owner.javaClass.getDeclaredField(name).apply { isAccessible = true }.get(owner)!!

    /** Puts [value] where the view model or one of its parts keeps its state. */
    fun <T> part(name: String, value: T, state: String = "_state") {
        compose.runOnUiThread { flow<T>(member(model, name), state).value = value }
        compose.waitForIdle()
    }

    fun app(change: AppUiState.() -> AppUiState) {
        compose.runOnUiThread { flow<AppUiState>(model, "_uiState").let { it.value = it.value.change() } }
        compose.waitForIdle()
    }

    fun signedIn(change: AppUiState.() -> AppUiState = { this }) = app {
        copy(
            isCompletingInitialSync = false,
            config = config.copy(serverUrl = "http://127.0.0.1:9", authKind = StoredAuthKind.BEARER, authToken = "token"),
        ).change()
    }

    private fun named(words: String) = hasText(words, substring = true) or hasContentDescription(words, substring = true)

    /** Brings it into a lazy list that has scrolled past it. */
    private fun find(what: SemanticsMatcher): Boolean {
        fun isThere() = compose.onAllNodes(what).fetchSemanticsNodes().isNotEmpty()
        if (isThere()) return true
        repeat(compose.onAllNodes(hasScrollToNodeAction()).fetchSemanticsNodes().size) { nth ->
            runCatching { compose.onAllNodes(hasScrollToNodeAction())[nth].performScrollToNode(what) }
            if (isThere()) return true
        }
        return false
    }

    fun tap(words: String) {
        val button = hasClickAction() and named(words)
        assertTrue("$words is not there", find(button))
        compose.onAllNodes(button).onLast().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
    }

    /** Types into the field called [label], or into the last one. */
    fun type(label: String? = null, words: String = TYPED, isKept: Boolean = true) {
        val field = if (label == null) hasSetTextAction() else hasSetTextAction() and named(label)
        assertTrue("No field $label", find(field))
        compose.onAllNodes(field).onLast().performTextReplacement(words)
        compose.waitForIdle()
        if (isKept) stays += hasSetTextAction() and hasText(words)
    }

    /** What only this sheet says. */
    fun stays(vararg words: String) {
        words.forEach { stays += named(it) }
    }

    fun stays(what: SemanticsMatcher) {
        stays += what
    }

    /** The sheet moves the focus to [field]. On a turned phone that would open the keyboard again. */
    fun asksFor(field: String) {
        val focused = isFocused() and named(field)
        compose.onNode(focused).assertExists()
        asked += focused
    }

    /** A sheet over another one is drawn in front of it, and only the front one tells the notice. */
    fun tellsOnce(words: String) {
        val windows = WindowInspector.getGlobalWindowViews()
        compose.runOnUiThread { windows.forEach { it.dispatchWindowFocusChanged(it === windows.last()) } }
        app { copy(notice = UiNotice(words, isError = true)) }
        assertEquals(words, 1, compose.onAllNodes(hasText(words)).fetchSemanticsNodes().size)
        app { copy(notice = null) }
    }

    /** A window that lies under another one is not open for the listener. */
    private val inFront = SemanticsMatcher("is in the window in front") {
        (it.root as ViewRootForTest).view.rootView === WindowInspector.getGlobalWindowViews().last()
    }

    private fun assertOpen(moment: String) =
        stays.forEach { assertTrue("$moment: no ${it.description} in front", find(it and inFront)) }

    private fun scrollDown() {
        val scrolls = SemanticsMatcher.keyIsDefined(SemanticsActions.ScrollBy)
        repeat(compose.onAllNodes(scrolls).fetchSemanticsNodes().size) { nth ->
            // Scrolling can take one of them out of sight.
            val here = compose.onAllNodes(scrolls).fetchSemanticsNodes().size
            if (nth < here) compose.onAllNodes(scrolls)[nth].performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, 5_000f) }
        }
        compose.waitForIdle()
    }

    private fun openKeyboard() {
        compose.runOnUiThread {
            val window = WindowInspector.getGlobalWindowViews().last()
            val keyboard = Insets.of(0, 0, 0, window.height * 2 / 5)
            window.dispatchApplyWindowInsets(
                WindowInsets.Builder().setInsets(WindowInsets.Type.ime(), keyboard)
                    .setVisible(WindowInsets.Type.ime(), true).build(),
            )
        }
        compose.waitForIdle()
    }

    /** New qualifiers put the text back to its normal size. */
    private fun configure(qualifiers: String) {
        RuntimeEnvironment.setQualifiers(qualifiers)
        RuntimeEnvironment.setFontScale(text)
    }

    private fun buildAgain(qualifiers: String) {
        configure(qualifiers)
        val before = compose.activity
        compose.activityRule.scenario.recreate()
        compose.waitForIdle()
        assertTrue("It is the same activity", before !== compose.activity)
        val now = compose.activity.resources.configuration
        assertEquals(qualifiers == PHONE, now.orientation == Configuration.ORIENTATION_PORTRAIT)
        assertEquals(text, now.fontScale)
    }

    @Test
    fun staysOpenWithWhatWasTyped() {
        compose.waitUntil(10_000) { !model.uiState.value.isBooting }
        opened.open(this)
        assertTrue("Nothing to look for", stays.isNotEmpty())
        assertOpen("opened")
        for (qualifiers in if (opened.isTv) listOf(TV, TV) else listOf(SIDEWAYS, PHONE)) {
            openKeyboard()
            scrollDown()
            buildAgain(qualifiers)
            assertOpen(qualifiers)
            asked.forEach { compose.onAllNodes(it).assertCountEquals(0) }
            // A remote starts from what has the focus.
            if (opened.isTv) assertTrue("Nothing has the focus", find(isFocused()))
        }
    }

    companion object {
        private val songs = List(20) { queueTrack("Song $it") }
        private val shared = listOf("Moth Lantern", "Cold Frame", "Wisteria")
        private val queue = queueState(List(20) { "Song $it" }, playing = 1, endless = setOf("Song 19"))
        private val artist = FfiOnlineArtistMatch("ar", "Hollow Pines", null, null, null, "mbid-ar", "musicbrainz")
        private val album = FfiOnlineAlbumMatch(
            "al", "Night Garden", "Hollow Pines", "ar", "2024", null, "mbid-al", listOf("Album"), 20u, "musicbrainz",
        )
        private val found = List(20) {
            FfiOnlineTrackMatch(
                "tr$it", "mbid-$it", "mbid-al", "Song $it", "Hollow Pines", "ar", "Night Garden", "al", 200u, 2024u, null, null,
                "musicbrainz",
            )
        }

        private fun mix(slug: String, title: String, kind: String = "moment") = ContextualMixUi(
            slug = slug, kind = kind, i18nKey = "", title = title, subtitle = "Slow songs for late hours", countryCode = null,
            localPct = null, ownedPct = 90, offlinePriority = false, excludeFromCoreTaste = false,
            steering = CultureSteeringOption.BALANCED, activeFrom = null, activeUntil = null, expiresAt = null,
            navidromePlaylistId = null, trackCount = 20, targetTracks = 20,
        )

        private fun playlist(name: String) = FfiPlaylist(
            id = name, name = name, comment = null, owner = null, songCount = 20L, durationSecs = 4_000L, coverArtId = null,
            isSmart = false, kind = "user", slug = null, changedAt = null, offlinePriority = false, updatedAt = 0L,
        )

        private val roadTrip = ContainerDetailUi(
            id = "Road trip", kind = ContainerKind.USER_PLAYLIST, title = "Road trip", subtitle = "20 songs", coverArtId = null,
            pinTarget = null, isPinned = false, tracks = songs,
        )

        private val waiting = FfiTransferItem(
            id = "nine", item = "Low Water.flac", source = "peer", backend = "slskd", batchId = "b", batchLabel = "Night Garden",
            title = "Low Water", artist = "Hollow Pines", state = FfiTransferState.NEEDS_MATCH, progress = 100.0, speedBps = 0.0,
            sizeBytes = 1000uL, transferredBytes = 1000uL, error = null, skipReason = null, candidateCount = null,
            canCancel = false, needsAttention = true, isActive = false,
            problem = null, menu = emptyList(), importSent = false, isChecking = false, details = null,
        )
        private val transfers = FfiTransferGroup(
            groupId = "b", batchId = "b", isAlbum = false, title = "Low Water", artist = "Hollow Pines",
            section = FfiTransferSection.NEEDS_MATCH, notes = emptyList(), percent = 100u, items = listOf(waiting),
            activeCount = 0u, needsAttentionCount = 1u, completedCount = 0u, keptItem = waiting.item, importSent = false,
            lossyService = null, removable = emptyList(), ending = null, check = null, main = FfiTransferAction.CHOOSE_MATCH,
            menu = listOf(FfiTransferAction.DETAILS), opensDetails = false,
            details = noTransferDetails.copy(service = "Soulseek", sizeBytes = 1000uL),
        )

        private fun AppUiState.transferring() = copy(
            showTransfersSheet = true,
            transferSnapshot = FfiTransferSnapshot(
                connected = true, freshness = FfiFreshness.LIVE, items = listOf(waiting), groups = listOf(transfers), history = emptyList(), activeCount = 0u,
                needsAttentionCount = 1u,
            ),
        )

        private fun AppUiState.importing() = copy(
            showTransfersSheet = true,
            libraryImports = LibraryImportsUiState(
                cards = listOf(importCard(open = openSongs(FfiOpenKind.NEEDS_MATCH, importSong("Cold Frame"), needsMatch = 1))),
                openSongs = 1,
            ),
        )

        private fun AppUiState.playing() = copy(
            queueTracks = queue.queueTracks, playback = queue.playback, currentTrackDetails = queue.queueTracks[1],
            showNowPlayingSheet = true,
        )

        private val collection = ResolvedShareUrlUi.Collection(
            platform = "spotify", sourceUrl = "https://open.spotify.com/playlist/1",
            title = "Night Garden Radio",
            tracks = List(20) { SharePreviewTrackUi(it, "Hollow Pines", "Song $it", if (it < 2) "in_library" else "missing", null) },
        )

        private val review = PlaylistReviewUi(collection, hasFolder = true)
        private val imported = review.importing("one")!!.answered(
            Result.success(
                CommitPlaylistImportResult(
                    batchId = "batch-1", playlistId = "pl-1", playlistName = "Night Garden Radio",
                    alreadyInLibrary = 2, queuedForDownload = 0, alreadyRunning = 0, refused = 18,
                    outcomes = (2 until 20).map {
                        ImportOutcomeUi(it, ImportOutcomeStatus.REFUSED, ImportRefusal.DOWNLOAD_LIMIT, canRetry = true)
                    },
                ),
            ),
        )

        private fun TurnedPhoneTest.importing(step: ShareCaptureUiState) {
            signedIn()
            part("shareCaptureController", step)
        }

        private val sheets = listOf(
            Opened("the sign-in page") {
                tap("Sign in with password")
                type("Server Address", ADDRESS)
                type("Username")
                app { copy(failedSignIn = FailedSignIn(SignInPlace.PASSWORD, SignInFailure.NoAnswer, 1)) }
            },
            Opened("a refused pairing code") {
                part("devicePairingController", DevicePairingUiState(isSheetOpen = true))
                tap("Enter Code")
                type("Pairing Code", "K7P4-M9")
                part("devicePairingController", DevicePairingUiState(isSheetOpen = true, failure = SignInFailure.CodeIncomplete))
                asksFor("Pairing Code")
            },
            Opened("a pairing code of an open address") {
                val pending = ParsedPairingUri("http://music.example.com", "token")
                part("devicePairingController", DevicePairingUiState(isSheetOpen = true, pendingCleartextConfirm = pending))
                stays("Unencrypted Server Address")
            },
            Opened("the sleep timer") {
                signedIn { playing() }
                tap("Sleep Timer")
                stays("Fade out gently")
            },
            Opened("the name of a queue to save") {
                signedIn { playing().copy(showQueueSheet = true, saveQueue = SaveQueueUi(songs.map { it.id })) }
                type("Playlist name")
            },
            Opened("the move of a song in the queue") {
                signedIn { playing().copy(showQueueSheet = true) }
                tap("Edit")
                tap("Move Song 3")
                stays("Move down")
            },
            Opened("the name of this phone") {
                val phone = FfiConnectDevice("phone", "Pixel", FfiDevicePlatform.ANDROID, false, 1L, null)
                val web = FfiConnectDevice("web", "Studio PC", FfiDevicePlatform.WEB, true, 1L, null)
                signedIn {
                    copy(
                        config = config.copy(deviceId = "phone", deviceName = "Pixel"), showConnectSheet = true,
                        connectState = FfiConnectState(true, listOf(phone, web), web.deviceId, emptyMap()),
                    )
                }
                tap("Rename this device")
                type()
            },
            Opened("the question which music plays there") {
                val held = remoteSnapshot(listOf("their"))
                val kitchen = FfiConnectDevice("web", "Kitchen", FfiDevicePlatform.WEB, true, 1L, held)
                signedIn {
                    playing().copy(
                        config = config.copy(deviceId = "phone", deviceName = "Pixel"), showConnectSheet = true,
                        connectState = FfiConnectState(true, listOf(kitchen), kitchen.deviceId, emptyMap()),
                    )
                }
                model.connectController.moves.askWhich(MoveQuestion(MoveEnd(kitchen.deviceId, kitchen.name), held))
                compose.waitForIdle()
                stays("What should play there?")
            },
            Opened("the details of a download") {
                signedIn { transferring() }
                tap("More options for Low Water")
                tap("Details")
                stays("Details for Low Water")
            },
            Opened("the matches of a download") {
                val open = MatchPickerUiState(MatchDraft.of(matches(kind = FfiMatchKind.TRACK)), isOpen = true)
                signedIn { transferring().copy(matchPickers = mapOf(waiting.item to open)) }
                type("MusicBrainz")
            },
            Opened("the matches of a song from a folder import") {
                signedIn { importing() }
                tap("Choose match")
                type("MusicBrainz")
            },
            Opened("the details of a folder import") {
                signedIn { importing() }
                tap("More options for Incoming")
                tap("Details")
                stays("/music/Incoming")
            },
            Opened("the details of a song from a folder import") {
                signedIn { importing() }
                tap("More options for Cold Frame")
                tap("Details")
                stays("In the words of the server")
            },
            Opened("the question before cancelling a folder import") {
                signedIn { importing() }
                tap("More options for Incoming")
                tap("Cancel remaining")
                stays("Keep importing")
            },
            Opened("the files to discard") {
                val files = List(20) { "$it Low Water.flac" }
                signedIn {
                    transferring().copy(
                        discardReview = DiscardReviewUiState(waiting.item, "Low Water", DiscardStep.Review("s1", files)),
                    )
                }
                stays("Delete 20 files")
            },
            Opened("the question before Offline only") {
                signedIn {
                    copy(
                        offlineQuestion = OfflineQuestion(
                            device = "Kitchen",
                            requested = true,
                            unanswered = false,
                            copying = true,
                            inPlace = false,
                        ),
                    )
                }
                stays("Turn on Offline only?")
            },
            Opened("the search of the settings") {
                signedIn { copy(showSettingsSheet = true) }
                type()
            },
            Opened("the question before disconnecting") {
                signedIn { copy(showSettingsSheet = true) }
                tap("Account")
                tap("Disconnect from server")
                stays("Disconnect from server?")
            },
            Opened("the change of the password") {
                signedIn { copy(showSettingsSheet = true, showChangePasswordDialog = true) }
                stays("Current password")
            },
            Opened("the reset of the volume") {
                signedIn { copy(config = config.copy(replayGainPreampDb = 2f), showSettingsSheet = true) }
                tap("Advanced")
                tap("Volume")
                tap("Restore defaults")
                stays("Reset volume on this phone?")
            },
            Opened("the reset of the queue timing") {
                signedIn {
                    copy(
                        playback = playback.copy(endlessBatchSize = 9, endlessSync = FfiEndlessSync.CURRENT), showSettingsSheet = true,
                    )
                }
                tap("Advanced")
                tap("Queue")
                tap("Restore defaults")
                stays("Reset queue timing")
            },
            Opened("the question before mixes are turned off") {
                val mixes = listOf(FfiDiscoveryMix("daily", true, "Daily", 20u, 7u), FfiDiscoveryMix("deep", true, "Deep", 20u, 7u))
                signedIn { copy(showSettingsSheet = true) }
                tap("Discovery")
                part(
                    "discoveryMixEditor",
                    DiscoveryMixState(FfiDiscoveryMixSettings(true, false, true, mixes, "user", "session", false)), "current",
                )
                tap("Discovery mixes")
                stays("Turn off")
            },
            Opened("the code for another device") {
                val code = PairingCode("pair-1", "https://music.example.com", "soulbeet://pair?v=1&s=a&t=b", "K7P4-M9X2", 90, false)
                signedIn { copy(showSettingsSheet = true) }
                tap("Account")
                part(
                    "linkDeviceController",
                    LinkDeviceState("alice", code.serverUrl, false, LinkDeviceView(LinkPhase.Live, code, leftSecs = 85, lastsSecs = 90)),
                )
                tellsOnce("You are already signed in")
                stays("K7P4")
            },
            Opened("another device that is linked") {
                signedIn { copy(showSettingsSheet = true) }
                tap("Account")
                part(
                    "linkDeviceController",
                    LinkDeviceState("alice", "https://music.example.com", false, LinkDeviceView(LinkPhase.Linked("Living Room TV"))),
                )
                stays("Connected to Living Room TV")
            },
            Opened("the name of a mix saved as playlist") {
                signedIn { copy(selectedMixDetail = MixDetailUi(mix("late_night", "Late Night"), songs, isLoading = false)) }
                tap("Mix actions")
                tap("Save as Playlist")
                type("Playlist Name")
                type("Description")
            },
            Opened("the songs of an album") {
                val album = songs.mapIndexed { nth, song -> song.copy(isDiscovery = nth == 2) }
                signedIn { copy(selectedContainer = roadTrip.copy(kind = ContainerKind.ALBUM, title = "Night Garden", tracks = album)) }
                stays("Album actions", "Drop")
            },
            Opened("the new name of a playlist") {
                signedIn { copy(selectedContainer = roadTrip) }
                tap("Playlist actions")
                tap("Edit")
                type("Playlist Name")
            },
            Opened("the question before a playlist is deleted") {
                signedIn { copy(selectedContainer = roadTrip) }
                tap("Playlist actions")
                tap("Delete")
                stays("Delete Playlist?")
            },
            Opened("the sound of a song") {
                val similar = List(20) { SimilarLibraryTrackUi("s$it", "Similar $it", "Mira Vale") }
                signedIn()
                part(
                    "vibeStudioController",
                    VibeStudioUiState(
                        soundSheetSeed = TrackSoundSeedUi("s", "Cold Frame", "Hollow Pines"),
                        soundProfile = TrackSoundProfileUi("s", similarTracks = similar),
                    ),
                )
                stays("Similar 0")
            },
            Opened("an album to download") {
                signedIn { copy(catalogPages = listOf(RemoteAlbumDetailUi(album, found, isLoading = false))) }
                stays("Song 19")
            },
            Opened("an artist to download from") {
                val detail = FfiRemoteArtistDetail(artist, "musicbrainz", emptyList(), found, listOf(album))
                signedIn { copy(catalogPages = listOf(RemoteArtistDetailUi(artist, detail, isLoading = false))) }
                stays("Hollow Pines")
            },
            Opened("the details of a source") {
                val pick = FakeSourcePick(now = pickView())
                signedIn()
                part("sourcePicks", SourcePickUi(SourcePickFor("codes", driftwoodCodes), pick.view(), pick), "current")
                tap("Details for Driftwood Codes")
                stays("prism")
            },
            Opened("a song to remove") {
                val others = List(20) { ListenerProtectionUi("other_listener_mark", "Listener $it") }
                val preview = DeleteGuardPreviewUi(
                    songId = "s1", trackTitle = "Cold Frame", trackArtist = "Hollow Pines", isPendingDiscovery = false,
                    discoveryTrackId = null, canDelete = false, soleOwner = false, otherListeners = others,
                    ownPlaylists = emptyList(), blockReason = null,
                )
                signedIn { copy(songRemoval = SongRemovalUi("s1", "Cold Frame", "Hollow Pines", preview)) }
                stays("Listener 19")
            },
            Opened("an album to delete") {
                signedIn { copy(albumDeletion = AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines", null)) }
                stays("Night Garden")
            },
            Opened("the versions of an album") {
                val versions = List(20) { AlbumEditionUi("e$it", "Night Garden", "${2000 + it}", "FR", null, 10, "CD") }
                signedIn { copy(albumEditions = AlbumEditionsUi("al-1", "Night Garden", "Hollow Pines", versions)) }
                stays("2019")
            },
            Opened("whom to share with") {
                val listeners = List(20) { FfiShareRecipient("id$it", "Listener $it", 0u, 1u) }
                signedIn {
                    copy(
                        shareSheet = ShareSheetUiState(
                            target = ShareTarget.Track("1", "Cold Frame", "Hollow Pines", "Night Garden"), recipients = listeners,
                            isLoadingRecipients = false, selectedRecipientIds = setOf("id19"),
                        ),
                    )
                }
                stays("Listener 19", "Share with 1 user")
            },
            Opened("what was shared") {
                val entries = List(20) {
                    FfiShareHistoryEntry(
                        "$it", "b$it", "u1", "Alex", "u2", "Jo", "s$it", null, "", "", "Hollow Pines", "Night Garden", "Shared $it",
                        "hardlink", "share", "2026-03-05T13:30:00Z",
                    )
                }
                signedIn { copy(shareHistory = ShareHistoryUiState(isOpen = true, entries = entries)) }
                stays("Shared 19")
            },
            Opened("the notifications") {
                val news = (19 downTo 0).fold(Inbox()) { inbox, nth ->
                    val message = FfiUserNotification(
                        "$nth", "share", "News $nth", "Shared by Jo", null, "2026-03-05T13:30:00Z", null,
                    )
                    inbox.arrived(message).first
                }
                signedIn()
                part("shareInbox", ShareInboxUi(news, isOpen = true), "current")
                stays("News 19")
            },
            Opened("the songs that were shared") {
                val tracks = shared.map {
                    FfiShareBatchTrack(
                        it, it, "Hollow Pines", "Night Garden", 252u, it, "album-1", null, FfiShareBatchTrackStatus.READY,
                    )
                }
                val detail = FfiShareBatchDetail(
                    batchId = "batch", senderUsername = "Alex", recipientUsernames = emptyList(), isRecipient = true,
                    createdAt = "2026-12-19T15:00:00Z", isAlbum = true, albumName = "Night Garden", albumId = "album-1",
                    coverArtId = null, alreadyOwnedCount = 0u, indexingCount = 0u, tracks = tracks,
                )
                signedIn { copy(sharedBatch = SharedBatchUiState(isOpen = true, detail = detail)) }
                stays("Wisteria")
            },
            Opened("the name of a playlist for a song") {
                signedIn {
                    copy(playlists = List(20) { playlist("Playlist $it") }, addToPlaylist = PlaylistAddition("Cold Frame", "", listOf("1")))
                }
                tap("New")
                type("Playlist Name")
            },
            Opened("the name of a new playlist") {
                signedIn { copy(selectedTab = AppTab.LIBRARY, libraryCategory = LibraryCategory.PLAYLISTS, hasLoadedLibrarySnapshot = true) }
                tap("New")
                type("Playlist Name")
            },
            Opened("all moments") {
                val moments = List(12) { mix("moment_$it", "Moment $it") }
                signedIn { copy(selectedTab = AppTab.DISCOVER, contextualMixes = moments, showAllMomentsSheet = true) }
                stays("All Moments")
            },
            Opened("the time capsules") {
                val decades = listOf("1970s", "1980s", "1990s").map { mix("decade_$it", it, "decade") }
                signedIn { copy(selectedTab = AppTab.DISCOVER, contextualMixes = decades, showTimeCapsulesSheet = true) }
                stays("Time Capsules")
            },
            Opened("taste and weather") {
                val profile = UserCultureProfileUi("FR", listOf("fr"), 0.5f, emptyList(), emptyList())
                signedIn {
                    copy(selectedTab = AppTab.DISCOVER, hasLoadedCultureProfile = true, cultureProfile = profile, showCultureEditor = true)
                }
                type("Home Country", "BE")
                type("Weather City")
            },
            Opened("a mix to save") {
                signedIn { copy(selectedTab = AppTab.DISCOVER) }
                part(
                    "vibeStudioController",
                    VibeStudioUiState(
                        discoverMode = DiscoverStudioMode.PLAY_A_MOOD, showSaveMixSheet = true, saveMixFailed = NotSaved.REFUSED,
                    ),
                )
                type("Mix Name")
                type("Short Note")
                tap("Expand schedule")
                tap("Evening")
                tap("Fri")
                tap("Rainy")
                stays(hasText("17:00 to 21:00", substring = true) and hasText("Fri", substring = true) and hasText("Rainy", substring = true))
            },
            Opened("the question before a mix is deleted") {
                val mine = ContextualMixDefinitionUi("mine", ownerUserId = "me", customName = "Rainy desk")
                signedIn { copy(selectedTab = AppTab.DISCOVER) }
                part(
                    "vibeStudioController",
                    VibeStudioUiState(discoverMode = DiscoverStudioMode.LIVING_MIXES, mixDefinitions = listOf(mine)),
                )
                tap("Delete")
                stays("Delete Living Mix?")
            },
            Opened("a song sent to the app") {
                signedIn()
                part(
                    "shareCaptureController",
                    ShareCaptureUiState(
                        isOpen = true, rawText = "https://example.com/1",
                        resolved = ResolvedShareUrlUi.Track("spotify", "https://example.com/1", "Hollow Pines", "Cold Frame"),
                    ),
                )
                stays("Cold Frame")
            },
            Opened("the link of a playlist to import") {
                val kept = KeptImportUi(collection, imported.result!!)
                importing(ShareCaptureUiState(isOpen = true, isImport = true, isEditingLink = true, kept = kept, offered = kept))
                type("Playlist URL", collection.sourceUrl)
                stays("Review songs")
            },
            Opened("the link of a playlist while it is read") {
                importing(ShareCaptureUiState(isOpen = true, isImport = true, isResolving = true, rawText = collection.sourceUrl))
                stays("Checking library...")
            },
            Opened("the songs of a playlist to import") {
                importing(ShareCaptureUiState(isOpen = true, rawText = collection.sourceUrl, review = review))
                type()
                tap("Song 19")
                stays(hasText("Song 19") and isOff())
                stays("19 selected", "Import 19 songs")
            },
            Opened("a running import") {
                val running = review.rename(TYPED).toggle(19).importing("one")
                importing(ShareCaptureUiState(isOpen = true, rawText = collection.sourceUrl, review = running))
                stays(hasText("Song 19") and isOff())
                stays(TYPED, "Importing...")
            },
            Opened("the result of an import") {
                importing(ShareCaptureUiState(isOpen = true, rawText = collection.sourceUrl, review = imported))
                stays("2 of 20 songs added or queued", "Review songs", "View activity")
            },
            Opened("the songs that could not start") {
                importing(ShareCaptureUiState(isOpen = true, rawText = collection.sourceUrl, review = imported.openRefused()))
                tap("Song 19")
                stays(hasText("Song 19") and isOff())
                stays("Try 17 songs again")
            },
            Opened("the songs that are tried again") {
                val again = imported.openRefused().copy(stage = ReviewStage.RETRYING)
                importing(ShareCaptureUiState(isOpen = true, rawText = collection.sourceUrl, review = again))
                stays(hasText("Song 19") and isOn())
                stays("Trying again...")
            },
            Opened("the address on a TV", isTv = true) {
                type("Soulbeet Server Address", ADDRESS)
            },
            Opened("the code on a TV", isTv = true) {
                type("Soulbeet Server Address", ADDRESS, isKept = false)
                tap("Continue")
                tap("K")
                stays(hasContentDescription("Pairing Code") and hasText("K"))
            },
            Opened("the question before a TV is disconnected", isTv = true) {
                signedIn { copy(config = config.copy(deviceName = "Living room")) }
                tap("Living room")
                stays("Disconnect from server?")
            },
            Opened("the home of a TV", isTv = true) {
                signedIn { copy(config = config.copy(deviceName = "Living room")) }
                stays("Living room")
            },
            Opened("the player of a TV", isTv = true) {
                signedIn { playing() }
                stays("Song 1")
            },
        )

        private val texts = listOf(1f, 2f)

        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0}, text {1}")
        fun all(): List<Array<Any>> = sheets.flatMap { sheet -> texts.map { arrayOf<Any>(sheet, it) } }
    }
}
