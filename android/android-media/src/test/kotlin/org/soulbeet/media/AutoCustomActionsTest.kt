package org.soulbeet.media

import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.CommandButton
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiOutboxMutation

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class AutoCustomActionsTest {

    @Test
    fun pendingDiscoveryShowsKeepAndReversibleSkip() {
        val layout = AutoCustomActions.buildCustomLayout(
            TrackActionContext(
                trackId = "disc-1",
                isPendingDiscovery = true,
                isStarred = false,
            ),
        )

        assertEquals(2, layout.size)
        assertEquals(AutoCustomActions.ACTION_KEEP_DISCOVERY, layout[0].sessionCommand?.customAction)
        assertEquals(R.drawable.ic_soulbeet_keep, layout[0].iconResId)
        assertEquals(AutoCustomActions.ACTION_SKIP_DISCOVERY, layout[1].sessionCommand?.customAction)
        assertEquals(CommandButton.ICON_NEXT, layout[1].icon)
        assertEquals("Skip", layout[1].displayName)
    }

    @Test
    fun withOneStarAndSkipChosenADiscoverySongShowsKeepAndDrop() {
        val layout = AutoCustomActions.buildCustomLayout(
            TrackActionContext("disc-1", isPendingDiscovery = true, isStarred = false),
            secondaryLibraryAction = LibrarySecondaryAction.DISLIKE_SKIP,
        )
        assertEquals(listOf("Keep", "Drop"), layout.map { it.displayName })
        assertEquals(AutoCustomActions.ACTION_DROP_DISCOVERY, layout[1].sessionCommand?.customAction)
        assertEquals(R.drawable.ic_soulbeet_thumb_down, layout[1].iconResId)
    }

    @Test
    fun noPressCountsWhileTheNextSongTakesThePlaceOfADecidedOne() {
        var now = 1_000L
        val lock = SongDecisionLock { now }
        assertFalse(lock.isClosed)
        lock.close()
        now += 599L
        assertTrue(lock.isClosed)
        now += 1L
        assertFalse(lock.isClosed)
    }

    @Test
    fun discoverySkipLeavesSongAndRatingAlone() = runTest {
        val core = FakeCoreClient()
        val pending = TrackActionContext("a", isPendingDiscovery = true, isStarred = false)
        var skips = 0
        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { pending },
            onUpdateTrackContext = { error("Skip must leave the track unchanged") },
            onRefreshCustomLayout = { error("The next track owns its layout") },
            onSkipToNext = { skips++; true },
        )
        assertEquals(SessionResult.RESULT_SUCCESS, handler.handle(AutoCustomActions.ACTION_SKIP_DISCOVERY).resultCode)
        assertEquals(1, skips)
        assertTrue(core.enqueuedMutations.isEmpty())
    }

    @Test
    fun commandsAreBoundToOneOccurrenceAndRejectStaleOrDuplicateTaps() {
        val pending = TrackActionContext("a", isPendingDiscovery = true, isStarred = false)
        val first = TrackActionBindings(pending, LibrarySecondaryAction.START_RADIO, 1)
        val keep = first.layout.first().sessionCommand!!.customAction
        val second = TrackActionBindings(pending.copy(trackId = "b"), LibrarySecondaryAction.START_RADIO, 2)
        val repeated = TrackActionBindings(pending, LibrarySecondaryAction.START_RADIO, 3)

        assertNull(second.claim(keep, null))
        assertNull(repeated.claim(keep, null))
        assertNull(first.claim(AutoCustomActions.ACTION_SKIP_DISCOVERY, "a"))
        assertNull(first.claim(AutoCustomActions.ACTION_DROP_DISCOVERY, null))
        assertNull(first.claim(AutoCustomActions.ACTION_DROP_DISCOVERY, "b"))
        assertNull(first.claim(AutoCustomActions.ACTION_KEEP_DISCOVERY, null))
        assertNull(first.claim(AutoCustomActions.ACTION_KEEP_DISCOVERY, "b"))
        assertEquals(AutoCustomActions.ACTION_KEEP_DISCOVERY, first.claim(keep, null))
        assertNull(first.claim(keep, null))
        first.release()
        assertEquals(AutoCustomActions.ACTION_KEEP_DISCOVERY, first.claim(keep, null))
        first.retire()
        first.release()
        assertNull(first.claim(keep, null))
    }

    @Test
    fun offlineLibraryButtonsHideRadioAndRespectExplicitRatingPreference() {
        val song = TrackActionContext("a", isPendingDiscovery = false, isStarred = false)
        val offline = TrackActionBindings(song, LibrarySecondaryAction.START_RADIO, 1, allowRadio = false)
        assertEquals(listOf("Add to favorites"), offline.layout.map { it.displayName })
        val rating = TrackActionBindings(song, LibrarySecondaryAction.DISLIKE_SKIP, 2, allowRadio = false)
        assertEquals(listOf("Add to favorites", "1★ & Skip"), rating.layout.map { it.displayName })
    }

    @Test
    fun theHeartOfASeasonalSongSaysThatItAddsItToTheLibrary() = runTest {
        var current = TrackActionContext("a", isPendingDiscovery = false, isStarred = false, isSeasonal = true)
        fun heart() = AutoCustomActions.buildCustomLayout(current).first()
        assertEquals("Add to favorites and library", heart().displayName)
        assertEquals("the same heart", R.drawable.ic_soulbeet_heart_outline, heart().iconResId)

        var joined = 0
        val handler = AutoCustomActions.ActionHandler(
            core = FakeCoreClient(),
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { current },
            onUpdateTrackContext = { current = requireNotNull(it) },
            onRefreshCustomLayout = {},
            onSkipToNext = { error("The song plays on") },
            onJoinedLibrary = { joined++ },
        )
        val names = List(3) {
            assertEquals(SessionResult.RESULT_SUCCESS, handler.handle(AutoCustomActions.ACTION_STAR_TOGGLE).resultCode)
            heart().displayName.toString()
        }
        assertEquals(listOf("Remove from favorites", "Add to favorites", "Remove from favorites"), names)
        assertEquals("only the first press took it there", 1, joined)
    }

    @Test
    fun aRetiredOccurrenceCannotWriteWhenTheIoThreadBecomesAvailable() = runTest {
        val core = FakeCoreClient()
        val song = TrackActionContext("a", isPendingDiscovery = false, isStarred = false)
        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { song },
            canEnqueue = { false },
            onUpdateTrackContext = { error("Stale action") },
            onRefreshCustomLayout = { error("Stale action") },
            onSkipToNext = { error("Stale action") },
        )
        val result = handler.handle(AutoCustomActions.ACTION_DISLIKE_SKIP)
        assertEquals(SessionError.ERROR_INVALID_STATE, result.resultCode)
        assertTrue(core.enqueuedMutations.isEmpty())
    }

    @Test
    fun receivingTheDiscoveryIdDoesNotCancelKeep() = runTest {
        var current = TrackActionContext("a", isPendingDiscovery = true, isStarred = false)
        val core = FakeCoreClient().apply {
            onEnqueueMutationCallback = { current = current.copy(discoveryTrackId = "row") }
        }
        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { current },
            onUpdateTrackContext = { current = requireNotNull(it) },
            onRefreshCustomLayout = {},
            onSkipToNext = { error("Keep should preserve playback") },
        )
        assertEquals(SessionResult.RESULT_SUCCESS, handler.handle(AutoCustomActions.ACTION_KEEP_DISCOVERY).resultCode)
        assertFalse(current.isPendingDiscovery)
        assertEquals("row", current.discoveryTrackId)
        assertEquals(1, core.enqueuedMutations.size)
    }

    @Test
    fun savingRefreshesAlbumAndButtonsWithoutReplacingTheStream() {
        val item = AutoBrowseTree.mapTrack(
            track = FakeCoreClient.sampleTrack("a", album = "Discovery", isDiscovery = true),
            artAuthority = "org.soulbeet.art",
            mediaUri = SoulbeetDataSourceFactory.trackUri("a"),
            sourceLabel = "Weekly Radar",
            isOfflineCached = true,
        )
        val pending = AutoCustomActions.contextFromMediaItem(item)!!
        val saved = pending.copy(isPendingDiscovery = false)
        val updated = AutoCustomActions.withTrackContext(item, saved)
        assertEquals(item.mediaId, updated.mediaId)
        assertEquals(item.localConfiguration, updated.localConfiguration)
        assertEquals("Discovery", updated.mediaMetadata.albumTitle)
        assertEquals(saved, AutoCustomActions.contextFromMediaItem(updated))
        assertTrue(updated.mediaMetadata.extras!!.getBoolean(AutoBrowseTree.EXTRA_IS_OFFLINE_CACHED))
        assertEquals(pending, AutoCustomActions.contextFromMediaItem(item))
        val layout = AutoCustomActions.buildCustomLayout(saved)
        assertEquals(listOf("Add to favorites", "Track Radio"), layout.map { it.displayName })
    }

    @Test
    fun transitionDuringDiscoveryLookupCancelsTheWriteEvenForTheSameRecording() = runTest {
        var generation = 1
        val core = object : FakeCoreClient() {
            override suspend fun listDiscoveryTriage(pendingOnly: Boolean): List<FfiDiscoveryTrack> {
                generation++
                return emptyList()
            }
        }
        val pending = TrackActionContext("a", isPendingDiscovery = true, isStarred = false)
        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { pending },
            isCurrent = { generation == 1 },
            onUpdateTrackContext = { error("Wrong occurrence") },
            onRefreshCustomLayout = { error("Wrong occurrence") },
            onSkipToNext = { error("Wrong occurrence") },
        )
        val result = handler.handle(AutoCustomActions.ACTION_KEEP_DISCOVERY)
        assertEquals(SessionError.ERROR_INVALID_STATE, result.resultCode)
        assertTrue(core.enqueuedMutations.isEmpty())
    }

    @Test
    fun permanentLibraryShowsStarToggleAndConfiguredSecondarySlot() {
        val unstarredDislike = AutoCustomActions.buildCustomLayout(
            trackContext = TrackActionContext(
                trackId = "lib-1",
                isPendingDiscovery = false,
                isStarred = false,
            ),
            secondaryLibraryAction = LibrarySecondaryAction.DISLIKE_SKIP,
        )

        assertEquals(2, unstarredDislike.size)
        assertEquals(AutoCustomActions.ACTION_STAR_TOGGLE, unstarredDislike[0].sessionCommand?.customAction)
        assertEquals(R.drawable.ic_soulbeet_heart_outline, unstarredDislike[0].iconResId)
        assertEquals(AutoCustomActions.ACTION_DISLIKE_SKIP, unstarredDislike[1].sessionCommand?.customAction)
        assertEquals(R.drawable.ic_soulbeet_thumb_down, unstarredDislike[1].iconResId)

        val starredRadio = AutoCustomActions.buildCustomLayout(
            trackContext = TrackActionContext(
                trackId = "lib-1",
                isPendingDiscovery = false,
                isStarred = true,
            ),
            secondaryLibraryAction = LibrarySecondaryAction.START_RADIO,
        )

        assertEquals(2, starredRadio.size)
        assertEquals(AutoCustomActions.ACTION_STAR_TOGGLE, starredRadio[0].sessionCommand?.customAction)
        assertEquals(R.drawable.ic_soulbeet_heart_filled, starredRadio[0].iconResId)
        assertEquals(AutoCustomActions.ACTION_START_RADIO, starredRadio[1].sessionCommand?.customAction)
        assertEquals(R.drawable.ic_soulbeet_radio, starredRadio[1].iconResId)
    }

    @Test
    fun keepActionEnqueuesBeforeUpdatingContextAndRunsUiCallbacksOnCallerThread() = runTest {
        val callerThreadName = Thread.currentThread().name
        val events = mutableListOf<String>()
        val core = FakeCoreClient().apply {
            discoveryTracks.add(
                FfiDiscoveryTrack(
                    id = "dt-42",
                    songId = "song-99",
                    artist = "Parcels",
                    title = "Tieduprightnow",
                    album = null,
                    folderPath = null,
                    profileSlug = "balanced",
                    mixSlug = "weekly-radar",
                    status = "pending",
                    createdAt = null,
                    expiresAt = null,
                    reasonJson = null,
                    excludeFromCoreTaste = false,
                    updatedAt = 1_700_000_000L,
                ),
            )
            onEnqueueMutationCallback = { events.add("enqueue") }
        }

        var activeContext: TrackActionContext? = TrackActionContext(
            trackId = "song-99",
            isPendingDiscovery = true,
            isStarred = false,
        )
        var latestLayout: List<CommandButton> = emptyList()
        var skipped = false

        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.IO,
            currentTrackContextProvider = { activeContext },
            onUpdateTrackContext = {
                assertEquals(callerThreadName, Thread.currentThread().name)
                events.add("updateContext")
                activeContext = it
            },
            onRefreshCustomLayout = {
                assertEquals(callerThreadName, Thread.currentThread().name)
                events.add("refreshLayout")
                latestLayout = it
            },
            onSkipToNext = {
                skipped = true
                true
            },
        )

        val res = handler.handle(AutoCustomActions.ACTION_KEEP_DISCOVERY)

        assertEquals(SessionResult.RESULT_SUCCESS, res.resultCode)
        assertFalse("Keep must NOT skip playback", skipped)
        assertEquals(listOf("enqueue", "updateContext", "refreshLayout"), events)
        assertFalse(activeContext!!.isPendingDiscovery)
        assertEquals("Keep must NOT stamp a star rating", 0, activeContext!!.userRating)
        assertEquals(
            listOf(FfiOutboxMutation.Keep(songId = "song-99", discoveryTrackId = "dt-42", targetFolderId = null)),
            core.enqueuedMutations,
        )
        assertEquals(AutoCustomActions.ACTION_STAR_TOGGLE, latestLayout[0].sessionCommand?.customAction)
    }

    @Test
    fun failedEnqueueDoesNotDesyncContextOrLayout() = runTest {
        val core = FakeCoreClient().apply {
            enqueueMutationException = FfiException.Database("disk full")
        }
        val initial = TrackActionContext(
            trackId = "song-99",
            isPendingDiscovery = true,
            isStarred = false,
        )
        var activeContext: TrackActionContext? = initial
        var layoutRefreshed = false

        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { activeContext },
            onUpdateTrackContext = { activeContext = it },
            onRefreshCustomLayout = { layoutRefreshed = true },
            onSkipToNext = { true },
        )

        val res = handler.handle(AutoCustomActions.ACTION_KEEP_DISCOVERY)

        assertEquals(SessionError.ERROR_IO, res.resultCode)
        assertEquals(initial, activeContext)
        assertFalse("Layout must not refresh when mutation enqueue fails", layoutRefreshed)
    }

    @Test
    fun dropDiscoveryOnLastTrackClearsContextAndCustomLayoutWhenStopped() = runTest {
        val core = FakeCoreClient()
        var activeContext: TrackActionContext? = TrackActionContext(
            trackId = "song-last",
            isPendingDiscovery = true,
            isStarred = false,
            discoveryTrackId = "dt-last",
        )
        var latestLayout: List<CommandButton> = AutoCustomActions.buildCustomLayout(activeContext)

        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { activeContext },
            onUpdateTrackContext = { activeContext = it },
            onRefreshCustomLayout = { latestLayout = it },
            onSkipToNext = { false }, // no next item -> player stopped
        )

        val res = handler.handle(AutoCustomActions.ACTION_DROP_DISCOVERY)

        assertEquals(SessionResult.RESULT_SUCCESS, res.resultCode)
        assertNull("Stopping on last track must clear active context", activeContext)
        assertTrue("Stopping on last track must clear stale Keep/Drop custom layout", latestLayout.isEmpty())
        assertEquals(
            listOf(
                FfiOutboxMutation.Drop(
                    songId = "song-last",
                    discoveryTrackId = "dt-last",
                    confirmDelete = false,
                ),
            ),
            core.enqueuedMutations,
        )
    }

    @Test
    fun starToggleFlipsIconAndEnqueuesStarThenUnstar() = runTest {
        val core = FakeCoreClient()
        var activeContext: TrackActionContext? = TrackActionContext(
            trackId = "lib-7",
            isPendingDiscovery = false,
            isStarred = false,
        )
        var latestLayout: List<CommandButton> = emptyList()

        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { activeContext },
            onUpdateTrackContext = { activeContext = it },
            onRefreshCustomLayout = { latestLayout = it },
            onSkipToNext = { true },
        )

        handler.handle(AutoCustomActions.ACTION_STAR_TOGGLE)
        assertTrue(activeContext!!.isStarred)
        assertEquals(R.drawable.ic_soulbeet_heart_filled, latestLayout[0].iconResId)

        handler.handle(AutoCustomActions.ACTION_STAR_TOGGLE)
        assertFalse(activeContext!!.isStarred)
        assertEquals(R.drawable.ic_soulbeet_heart_outline, latestLayout[0].iconResId)

        assertEquals(
            listOf(
                FfiOutboxMutation.Star(songId = "lib-7", discoveryTrackId = null),
                FfiOutboxMutation.Unstar(songId = "lib-7", discoveryTrackId = null),
            ),
            core.enqueuedMutations,
        )
    }

    @Test
    fun dislikeSkipEnqueuesOneStarRatingAndSkipsToNext() = runTest {
        val core = FakeCoreClient()
        var activeContext: TrackActionContext? = TrackActionContext(
            trackId = "lib-9",
            isPendingDiscovery = false,
            isStarred = false,
        )
        var skipped = false

        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { activeContext },
            onUpdateTrackContext = { activeContext = it },
            onRefreshCustomLayout = {},
            onSkipToNext = {
                skipped = true
                true
            },
        )

        val res = handler.handle(AutoCustomActions.ACTION_DISLIKE_SKIP)

        assertEquals(SessionResult.RESULT_SUCCESS, res.resultCode)
        assertTrue(skipped)
        assertEquals(1, activeContext!!.userRating)
        assertEquals(
            listOf(FfiOutboxMutation.Rate(songId = "lib-9", rating = 1u, discoveryTrackId = null)),
            core.enqueuedMutations,
        )
    }

    @Test
    fun dropAlreadyEnqueuedNeverRemovesOrSkipsTheNewQueue() = runTest {
        val core = FakeCoreClient()
        var activeContext: TrackActionContext? = TrackActionContext(
            trackId = "song-disc-drop",
            isPendingDiscovery = true,
            isStarred = false,
            discoveryTrackId = "dt-drop-1",
        )
        core.onEnqueueMutationCallback = {
            activeContext = TrackActionContext("song-next", isPendingDiscovery = false, isStarred = false)
        }
        val removedFromQueue = mutableListOf<String>()
        var skipCalled = false

        val handler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { activeContext },
            onUpdateTrackContext = { activeContext = it },
            onRefreshCustomLayout = {},
            onSkipToNext = {
                skipCalled = true
                true
            },
            onRemoveTrackFromQueue = { id ->
                removedFromQueue.add(id)
                false
            },
        )

        val res = handler.handle(AutoCustomActions.ACTION_DROP_DISCOVERY)

        assertEquals(SessionResult.RESULT_SUCCESS, res.resultCode)
        assertFalse("Should not skip the newly active track", skipCalled)
        assertTrue(removedFromQueue.isEmpty())
        assertEquals(
            listOf(FfiOutboxMutation.Drop("song-disc-drop", "dt-drop-1", confirmDelete = false)),
            core.enqueuedMutations,
        )
        assertEquals("song-next", activeContext?.trackId)
    }

    @Test
    fun startRadioReturnsErrorWhenNoSimilarTracksFound() = runTest {
        val core = FakeCoreClient()
        val activeContext = TrackActionContext(
            trackId = "song-seed",
            isPendingDiscovery = false,
            isStarred = false,
        )

        val emptyHandler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { activeContext },
            onUpdateTrackContext = {},
            onRefreshCustomLayout = {},
            onSkipToNext = { true },
            onStartTrackRadio = { false },
        )
        val emptyRes = emptyHandler.handle(AutoCustomActions.ACTION_START_RADIO)
        assertEquals(SessionError.ERROR_BAD_VALUE, emptyRes.resultCode)
        assertTrue(
            emptyRes.extras.getString(AutoCustomActions.EXTRA_ERROR_MESSAGE).orEmpty().isNotBlank(),
        )

        val okHandler = AutoCustomActions.ActionHandler(
            core = core,
            ioDispatcher = Dispatchers.Unconfined,
            currentTrackContextProvider = { activeContext },
            onUpdateTrackContext = {},
            onRefreshCustomLayout = {},
            onSkipToNext = { true },
            onStartTrackRadio = { true },
        )
        assertEquals(SessionResult.RESULT_SUCCESS, okHandler.handle(AutoCustomActions.ACTION_START_RADIO).resultCode)
    }

    @Test
    fun starKeepAndDislikeSurvivePauseAndFocusLossWhileRadioAndRetiredOccurrenceAbort() = runTest {
        // 1. Star toggle completes and refreshes layout even if paused or focus is lost mid-mutation.
        run {
            val intent = TransportIntent()
            val core = FakeCoreClient().apply {
                onEnqueueMutationCallback = { intent.advance() } // pause or transient audio-focus loss
            }
            var activeContext: TrackActionContext? = TrackActionContext(
                trackId = "lib-1",
                isPendingDiscovery = false,
                isStarred = false,
            )
            var contextGeneration = 1L
            val displayed = TrackActionBindings(activeContext, LibrarySecondaryAction.DISLIKE_SKIP, contextGeneration)
            var refreshed = 0
            val handler = AutoCustomActions.ActionHandler(
                core = core,
                ioDispatcher = Dispatchers.Unconfined,
                secondaryLibraryActionProvider = { LibrarySecondaryAction.DISLIKE_SKIP },
                currentTrackContextProvider = { activeContext },
                isCurrent = {
                    isTrackActionCurrent(
                        action = AutoCustomActions.ACTION_STAR_TOGGLE,
                        displayed = displayed,
                        activeButtons = displayed,
                        activeContextGeneration = contextGeneration,
                        currentTrackId = "lib-1",
                        transportIntent = intent,
                        radioRequest = 0L,
                    )
                },
                canEnqueue = {
                    canEnqueueTrackAction(AutoCustomActions.ACTION_STAR_TOGGLE, displayed, intent, 0L)
                },
                onUpdateTrackContext = {
                    contextGeneration++
                    activeContext = it
                },
                onRefreshCustomLayout = { refreshed++ },
                onSkipToNext = { error("Star must not skip") },
            )
            // Pause before enqueue + transient focus loss during enqueue.
            intent.advance()
            assertEquals(SessionResult.RESULT_SUCCESS, handler.handle(AutoCustomActions.ACTION_STAR_TOGGLE).resultCode)
            assertTrue(activeContext!!.isStarred)
            assertEquals(1, refreshed)
            assertEquals(listOf(FfiOutboxMutation.Star("lib-1", null)), core.enqueuedMutations)
        }

        // 2. Keep completes and refreshes layout when paused / transient audio-focus loss.
        run {
            val intent = TransportIntent()
            val core = FakeCoreClient().apply {
                onEnqueueMutationCallback = { intent.advance() }
            }
            var activeContext: TrackActionContext? = TrackActionContext(
                trackId = "disc-1",
                isPendingDiscovery = true,
                isStarred = false,
                discoveryTrackId = "dt-1",
            )
            var contextGeneration = 2L
            val displayed = TrackActionBindings(activeContext, LibrarySecondaryAction.START_RADIO, contextGeneration)
            var refreshed = 0
            val handler = AutoCustomActions.ActionHandler(
                core = core,
                ioDispatcher = Dispatchers.Unconfined,
                currentTrackContextProvider = { activeContext },
                isCurrent = {
                    isTrackActionCurrent(
                        action = AutoCustomActions.ACTION_KEEP_DISCOVERY,
                        displayed = displayed,
                        activeButtons = displayed,
                        activeContextGeneration = contextGeneration,
                        currentTrackId = "disc-1",
                        transportIntent = intent,
                        radioRequest = 0L,
                    )
                },
                canEnqueue = {
                    canEnqueueTrackAction(AutoCustomActions.ACTION_KEEP_DISCOVERY, displayed, intent, 0L)
                },
                onUpdateTrackContext = {
                    contextGeneration++
                    activeContext = it
                },
                onRefreshCustomLayout = { refreshed++ },
                onSkipToNext = { error("Keep must not skip") },
            )
            intent.advance()
            assertEquals(SessionResult.RESULT_SUCCESS, handler.handle(AutoCustomActions.ACTION_KEEP_DISCOVERY).resultCode)
            assertFalse(activeContext!!.isPendingDiscovery)
            assertEquals(1, refreshed)
            assertEquals(listOf(FfiOutboxMutation.Keep("disc-1", "dt-1", null)), core.enqueuedMutations)
        }

        // 3. Dislike & Skip completes, updates context, refreshes layout, and skips when paused / focus lost.
        run {
            val intent = TransportIntent()
            val core = FakeCoreClient().apply {
                onEnqueueMutationCallback = { intent.advance() }
            }
            var activeContext: TrackActionContext? = TrackActionContext(
                trackId = "lib-2",
                isPendingDiscovery = false,
                isStarred = false,
            )
            var contextGeneration = 3L
            val displayed = TrackActionBindings(activeContext, LibrarySecondaryAction.DISLIKE_SKIP, contextGeneration)
            var refreshed = 0
            var skipped = 0
            val handler = AutoCustomActions.ActionHandler(
                core = core,
                ioDispatcher = Dispatchers.Unconfined,
                secondaryLibraryActionProvider = { LibrarySecondaryAction.DISLIKE_SKIP },
                currentTrackContextProvider = { activeContext },
                isCurrent = {
                    isTrackActionCurrent(
                        action = AutoCustomActions.ACTION_DISLIKE_SKIP,
                        displayed = displayed,
                        activeButtons = displayed,
                        activeContextGeneration = contextGeneration,
                        currentTrackId = "lib-2",
                        transportIntent = intent,
                        radioRequest = 0L,
                    )
                },
                canEnqueue = {
                    canEnqueueTrackAction(AutoCustomActions.ACTION_DISLIKE_SKIP, displayed, intent, 0L)
                },
                onUpdateTrackContext = {
                    contextGeneration++
                    activeContext = it
                },
                onRefreshCustomLayout = { refreshed++ },
                onSkipToNext = {
                    skipped++
                    true
                },
            )
            intent.advance()
            assertEquals(SessionResult.RESULT_SUCCESS, handler.handle(AutoCustomActions.ACTION_DISLIKE_SKIP).resultCode)
            assertEquals(1, activeContext!!.userRating)
            assertEquals(1, refreshed)
            assertEquals(1, skipped)
            assertEquals(listOf(FfiOutboxMutation.Rate("lib-2", 1u, null)), core.enqueuedMutations)
        }

        // 4. Start Radio still aborts on pause/focus loss, and retired bindings still abort Star.
        run {
            val intent = TransportIntent()
            val ctx = TrackActionContext("lib-3", isPendingDiscovery = false, isStarred = false)
            val displayed = TrackActionBindings(ctx, LibrarySecondaryAction.START_RADIO, 4L)
            val radioRequest = intent.advance(queueReplaced = true)
            assertTrue(
                isTrackActionCurrent(
                    AutoCustomActions.ACTION_START_RADIO, displayed, displayed, 4L, "lib-3", intent, radioRequest,
                ),
            )
            intent.advance() // pause/focus loss
            assertFalse(
                isTrackActionCurrent(
                    AutoCustomActions.ACTION_START_RADIO, displayed, displayed, 4L, "lib-3", intent, radioRequest,
                ),
            )
            assertFalse(canEnqueueTrackAction(AutoCustomActions.ACTION_START_RADIO, displayed, intent, radioRequest))

            // Retiring the track occurrence still aborts Star.
            displayed.retire()
            assertFalse(
                isTrackActionCurrent(
                    AutoCustomActions.ACTION_STAR_TOGGLE, displayed, displayed, 4L, "lib-3", intent, 0L,
                ),
            )
            assertFalse(canEnqueueTrackAction(AutoCustomActions.ACTION_STAR_TOGGLE, displayed, intent, 0L))
        }
    }
}
