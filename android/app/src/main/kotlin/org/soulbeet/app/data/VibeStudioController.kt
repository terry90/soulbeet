package org.soulbeet.app.data

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessRequest
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.util.Locale
import java.util.concurrent.atomic.AtomicLong

enum class DiscoverStudioMode(val label: String) {
    FOR_YOU("For You"),
    PLAY_A_MOOD("Play a Mood"),
    LIVING_MIXES("Living Mixes"),
    YOUR_SOUND("Your Sound"),
}

enum class LivingMixFilterTab(val label: String) {
    ALL("All Mixes"),
    CUSTOM("Your Mixes"),
    BUILTIN("Built-in"),
}

data class TrackSoundSeedUi(
    val songId: String,
    val title: String,
    val artist: String,
    val album: String? = null,
    val coverArtId: String? = null,
    val signalChainSummary: String? = null,
)

data class VibeStudioUiState(
    val discoverMode: DiscoverStudioMode = DiscoverStudioMode.FOR_YOU,
    val capabilities: VibeCapabilitiesUi? = null,
    val capabilitiesLoading: Boolean = false,
    val capabilitiesFailed: NoAnswer? = null,
    val filter: VibeFilterUi = VibeFilterUi(),
    val tuningMix: ContextualMixDefinitionUi? = null,
    val moodPreview: MoodPreview = MoodPreview(),
    val startingMood: StartingMood? = null,
    val showSaveMixSheet: Boolean = false,
    val editingMix: ContextualMixDefinitionUi? = null,
    val saveMixInFlight: Boolean = false,
    val saveMixFailed: NotSaved? = null,
    val mixDefinitions: List<ContextualMixDefinitionUi> = emptyList(),
    val mixDefinitionsLoading: Boolean = false,
    val mixDefinitionsError: String? = null,
    val mixFilterTab: LivingMixFilterTab = LivingMixFilterTab.ALL,
    val mutatingMixSlugs: Set<String> = emptySet(),
    val soundSheetSeed: TrackSoundSeedUi? = null,
    val soundProfile: TrackSoundProfileUi? = null,
    val soundProfileLoading: Boolean = false,
    val soundProfileOfflineFallback: Boolean = false,
    val soundProfileError: String? = null,
    val portrait: YourSoundPortraitUi? = null,
    val portraitLoading: Boolean = false,
    val portraitError: String? = null,
) {
    /** The named mood whose settings are exactly the ones on screen. */
    val selectedPreset: VibePresetUi?
        get() = capabilities?.presets?.firstOrNull { it.filter.sameRulesAs(filter) }

    /** Without the lists of the library there is nothing to choose from, whatever the preview says. */
    fun moodStage(trouble: NoAnswer?): MoodStage =
        if (capabilities != null) {
            moodPreview.stage(filter, trouble)
        } else {
            (trouble ?: capabilitiesFailed)?.let(MoodStage::FirstFailed) ?: MoodStage.Checking
        }

    val isSoundSheetOpen: Boolean
        get() = soundSheetSeed != null

    val hasOpenModal: Boolean
        get() = showSaveMixSheet || editingMix != null || soundSheetSeed != null
}

/**
 * Dedicated controller owning Play a Mood, Living Mixes Studio, Track Sound Profile
 * (online + offline client-core fallback), and Your Sound portrait state so MainViewModel
 * remains thin and focused.
 */
class VibeStudioController(
    private val apiClient: SoulbeetApiClient,
    private val scope: CoroutineScope,
    private val previewDebounceMs: Long = DEFAULT_PREVIEW_DEBOUNCE_MS,
    private val offlineSoundProfileProvider: suspend (songId: String, limit: Int) -> TrackSoundProfileUi? =
        { songId, limit -> loadOfflineTrackSoundProfile(SoulbeetCoreProvider.getOrNull(), songId, limit) },
    private val onMixesMutated: () -> Unit = {},
) {
    private val _state = MutableStateFlow(VibeStudioUiState())
    val state: StateFlow<VibeStudioUiState> = _state.asStateFlow()

    private val previewReqSeq = AtomicLong(0L)
    private val soundProfileReqSeq = AtomicLong(0L)
    private val shuffleSeedCounter = AtomicLong(System.currentTimeMillis() and 0xFFFF_FFFFL)

    private var previewJob: Job? = null
    private var connectedTo: String? = null
    private var moodLibrary: String? = null
    private var moodStarts = 0L
    private var soundProfileJob: Job? = null
    private var capabilitiesJob: Job? = null
    private var mixDefsJob: Job? = null
    private var portraitJob: Job? = null

    fun selectDiscoverMode(mode: DiscoverStudioMode, config: PersistedAppConfig) {
        _state.update { it.copy(discoverMode = mode) }
        when (mode) {
            DiscoverStudioMode.FOR_YOU -> Unit
            DiscoverStudioMode.PLAY_A_MOOD -> {
                if (!_state.value.capabilitiesLoading) loadCapabilities(config)
                val preview = _state.value.moodPreview
                if (!preview.pending && (preview.response == null || preview.outdated || preview.failed != null)) {
                    requestPreview(config, _state.value.filter, immediate = true)
                }
            }
            DiscoverStudioMode.LIVING_MIXES -> {
                loadMixDefinitions(config, force = _state.value.mixDefinitions.isEmpty())
            }
            DiscoverStudioMode.YOUR_SOUND -> {
                loadYourSoundPortrait(config, force = _state.value.portrait == null)
            }
        }
    }

    private fun loadCapabilities(config: PersistedAppConfig) {
        if (!useLibrary(config)) return
        capabilitiesJob?.cancel()
        capabilitiesJob = scope.launch {
            _state.update { it.copy(capabilitiesLoading = true, capabilitiesFailed = null) }
            val loaded = apiClient.fetchVibeCapabilities(config)
            if (loaded.exceptionOrNull() is CancellationException) throw CancellationException()
            loaded.onFailure { android.util.Log.w("SoulbeetMood", "Could not load the filters", it) }
            _state.update {
                it.copy(
                    capabilities = loaded.getOrNull() ?: it.capabilities,
                    capabilitiesLoading = false,
                    capabilitiesFailed = loaded.exceptionOrNull()?.let(NoAnswer::of),
                )
            }
        }
    }

    /** Asks again with the filters as they are now. An empty library can have songs by now. */
    fun retryMood(config: PersistedAppConfig) {
        if ((_state.value.capabilities?.totalTracks ?: 0L) == 0L) loadCapabilities(config)
        requestPreview(config, _state.value.filter, immediate = true)
    }

    fun onConnectionChanged(config: PersistedAppConfig) {
        val before = connectedTo
        val online = useLibrary(config)
        if (!online || before == connectedTo) return
        when (_state.value.discoverMode) {
            DiscoverStudioMode.FOR_YOU -> Unit
            DiscoverStudioMode.PLAY_A_MOOD -> retryMood(config)
            DiscoverStudioMode.LIVING_MIXES -> loadMixDefinitions(config, force = true)
            DiscoverStudioMode.YOUR_SOUND -> loadYourSoundPortrait(config, force = true)
        }
    }

    /**
     * Whether a library can answer. Replies on the way belong to the connection that asked for
     * them: without one the last answer is history, and another server is another library.
     */
    private fun useLibrary(config: PersistedAppConfig): Boolean {
        val library = config.serverUrl.takeIf { config.moodTrouble() == null }
        if (library != connectedTo) {
            connectedTo = library
            val isOther = library != null && moodLibrary != null && library != moodLibrary
            if (library != null) moodLibrary = library
            previewReqSeq.incrementAndGet()
            previewJob?.cancel()
            capabilitiesJob?.cancel()
            moodStarts++
            _state.update {
                it.copy(
                    capabilities = it.capabilities.takeUnless { isOther },
                    capabilitiesLoading = false,
                    capabilitiesFailed = null,
                    moodPreview = if (isOther) MoodPreview() else it.moodPreview.interrupted(),
                    startingMood = null,
                )
            }
        }
        return library != null
    }

    fun updateFilter(
        filter: VibeFilterUi,
        config: PersistedAppConfig,
        immediate: Boolean = false,
    ) {
        _state.update { it.copy(filter = filter) }
        requestPreview(config, filter, immediate = immediate)
    }

    fun applyPreset(preset: VibePresetUi, config: PersistedAppConfig) {
        updateFilter(filter = preset.filter, config = config, immediate = true)
    }

    fun resetFilter(config: PersistedAppConfig) {
        updateFilter(filter = VibeFilterUi(), config = config, immediate = true)
    }

    /** The filters of the edited mix become a new one, and the old one stays as it was. */
    fun saveAsNewMix() {
        _state.update {
            it.copy(tuningMix = null, editingMix = null, showSaveMixSheet = true, saveMixFailed = null)
        }
    }

    fun jumpToEra(startYear: Int, endYear: Int, config: PersistedAppConfig) {
        val nextFilter = VibeFilterUi(yearRange = startYear to endYear)
        _state.update {
            it.copy(
                discoverMode = DiscoverStudioMode.PLAY_A_MOOD,
                filter = nextFilter,
                tuningMix = null,
            )
        }
        if (_state.value.capabilities == null) {
            loadCapabilities(config)
        }
        requestPreview(config, nextFilter, immediate = true)
    }

    fun jumpToStyle(styleLabel: String, config: PersistedAppConfig) {
        val clean = styleLabel.trim()
        if (clean.isEmpty()) return
        val nextFilter = VibeFilterUi(styles = listOf(clean))
        _state.update {
            it.copy(
                discoverMode = DiscoverStudioMode.PLAY_A_MOOD,
                filter = nextFilter,
                tuningMix = null,
            )
        }
        if (_state.value.capabilities == null) {
            loadCapabilities(config)
        }
        requestPreview(config, nextFilter, immediate = true)
    }

    fun tuneMixInPlayAMood(mix: ContextualMixDefinitionUi, config: PersistedAppConfig) {
        val filter = mix.selectionRules?.vibe ?: VibeFilterUi(
            styles = mix.themeTags.take(3),
            yearRange = mix.selectionRules?.yearRange,
        )
        _state.update {
            it.copy(
                discoverMode = DiscoverStudioMode.PLAY_A_MOOD,
                filter = filter,
                tuningMix = mix,
            )
        }
        if (_state.value.capabilities == null) {
            loadCapabilities(config)
        }
        requestPreview(config, filter, immediate = true)
    }

    private fun requestPreview(
        config: PersistedAppConfig,
        filter: VibeFilterUi,
        immediate: Boolean,
    ) {
        if (!useLibrary(config)) return
        val reqId = previewReqSeq.incrementAndGet()
        previewJob?.cancel()
        _state.update { it.copy(moodPreview = it.moodPreview.asking()) }
        previewJob = scope.launch {
            if (!immediate && previewDebounceMs > 0L) {
                delay(previewDebounceMs)
            }
            if (reqId != previewReqSeq.get()) return@launch
            val reply = apiClient.previewVibeMix(
                config = config,
                filter = filter,
                limit = PREVIEW_TRACK_LIMIT,
                shuffleSeed = null,
            )
            if (reply.exceptionOrNull() is CancellationException) throw CancellationException()
            reply.onFailure { android.util.Log.w("SoulbeetMood", "Could not load the preview", it) }
            _state.update {
                if (reqId != previewReqSeq.get()) return@update it
                it.copy(
                    moodPreview = reply.fold(
                        onSuccess = { songs -> MoodPreview(asked = filter, response = songs) },
                        onFailure = { error -> it.moodPreview.unanswered(filter, NoAnswer.of(error)) },
                    ),
                )
            }
        }
    }

    /**
     * Loads the songs of the filters on screen, or of [preset]. Other filters take over from the
     * mix that is starting, and [stillWanted] says whether the player is still free for the mix.
     */
    suspend fun startMood(
        config: PersistedAppConfig,
        preset: VibePresetUi? = null,
        stillWanted: () -> Boolean = { true },
    ): MoodStart {
        val current = _state.value
        val filter = preset?.filter ?: current.filter
        if (current.startingMood?.filter == filter || !useLibrary(config)) return MoodStart.Ignored
        if (preset == null && !current.moodStage(trouble = null).playable) return MoodStart.Ignored
        val press = ++moodStarts
        _state.update { it.copy(startingMood = StartingMood(filter, preset?.id)) }
        try {
            val reply = apiClient.previewVibeMix(
                config = config,
                filter = filter,
                limit = MOOD_PLAY_LIMIT,
                shuffleSeed = shuffleSeedCounter.incrementAndGet(),
            )
            if (reply.exceptionOrNull() is CancellationException) throw CancellationException()
            if (press != moodStarts || !stillWanted()) return MoodStart.Ignored
            val songs = reply.getOrElse { error ->
                android.util.Log.w("SoulbeetMood", "Could not load the songs of a mix", error)
                return MoodStart.Failed
            }
            if (songs.tracks.isEmpty()) {
                if (_state.value.filter == filter) requestPreview(config, filter, immediate = true)
                return MoodStart.Empty
            }
            val named = preset ?: current.selectedPreset
            val title = named?.title ?: songs.generatedTitle.ifBlank { filter.suggestedTitle() }
            return MoodStart.Play(named, title, songs.tracks)
        } finally {
            if (press == moodStarts) _state.update { it.copy(startingMood = null) }
        }
    }

    // --- Save / Edit / Manage Living Mixes ---

    fun openSaveMixSheet() {
        _state.update { st ->
            val tuning = st.tuningMix
            if (tuning != null) {
                val updatedRules = (tuning.selectionRules ?: MixSelectionRulesUi()).copy(
                    yearRange = st.filter.yearRange,
                    vibe = st.filter,
                )
                st.copy(
                    showSaveMixSheet = false,
                    editingMix = tuning.copy(selectionRules = updatedRules),
                    saveMixFailed = null,
                )
            } else {
                st.copy(
                    showSaveMixSheet = true,
                    editingMix = null,
                    saveMixFailed = null,
                )
            }
        }
    }

    fun openEditMixSheet(mix: ContextualMixDefinitionUi) {
        _state.update {
            it.copy(
                showSaveMixSheet = false,
                editingMix = mix,
                saveMixFailed = null,
            )
        }
    }

    fun dismissMixEditor() {
        if (_state.value.saveMixInFlight) return
        _state.update {
            it.copy(
                showSaveMixSheet = false,
                editingMix = null,
                saveMixFailed = null,
            )
        }
    }

    fun setMixFilterTab(tab: LivingMixFilterTab) {
        _state.update { it.copy(mixFilterTab = tab) }
    }

    fun loadMixDefinitions(config: PersistedAppConfig, force: Boolean = true) {
        if (!force && _state.value.mixDefinitions.isNotEmpty()) return
        if (config.offlineOnly || !config.isConfigured) {
            _state.update {
                it.copy(
                    mixDefinitionsLoading = false,
                    mixDefinitionsError = if (it.mixDefinitions.isEmpty()) {
                        "Connect to your server to manage Living Mixes."
                    } else {
                        null
                    },
                )
            }
            return
        }
        mixDefsJob?.cancel()
        mixDefsJob = scope.launch {
            _state.update { it.copy(mixDefinitionsLoading = true, mixDefinitionsError = null) }
            apiClient.listContextualMixDefinitions(config).fold(
                onSuccess = { defs ->
                    _state.update {
                        it.copy(
                            mixDefinitions = defs,
                            mixDefinitionsLoading = false,
                            mixDefinitionsError = null,
                        )
                    }
                },
                onFailure = { err ->
                    if (err is CancellationException) throw err
                    _state.update {
                        it.copy(
                            mixDefinitionsLoading = false,
                            mixDefinitionsError = err.localizedMessage ?: "Could not load Living Mixes",
                        )
                    }
                },
            )
        }
    }

    suspend fun saveVibeAsLivingMix(
        config: PersistedAppConfig,
        request: SaveVibeMixRequestUi,
    ): Result<ContextualMixDefinitionUi> {
        if (config.offlineOnly || !config.isConfigured) {
            _state.update { it.copy(saveMixFailed = NotSaved.FAILED) }
            return Result.failure(IllegalStateException("Connect to your server to save a Living Mix."))
        }
        _state.update { it.copy(saveMixInFlight = true, saveMixFailed = null) }
        val result = apiClient.saveVibeAsLivingMix(config, request)
        result.fold(
            onSuccess = { saved ->
                _state.update { st ->
                    val updatedList = st.mixDefinitions.filterNot { it.slug == saved.slug } + saved
                    st.copy(
                        mixDefinitions = updatedList,
                        showSaveMixSheet = false,
                        editingMix = null,
                        saveMixInFlight = false,
                        saveMixFailed = null,
                    )
                }
                onMixesMutated()
            },
            onFailure = { err ->
                if (err is CancellationException) throw err
                android.util.Log.w("SoulbeetMood", "Could not save a Living Mix", err)
                _state.update {
                    it.copy(
                        saveMixInFlight = false,
                        saveMixFailed = NotSaved.of(err),
                    )
                }
            },
        )
        return result
    }

    suspend fun updateExistingLivingMix(
        config: PersistedAppConfig,
        existing: ContextualMixDefinitionUi,
        title: String,
        subtitle: String?,
        hourWindow: HourWindowUi?,
        daysOfWeek: List<Int>,
        weatherConditions: List<WeatherConditionUi>,
        accent: String?,
    ): Result<ContextualMixDefinitionUi> {
        if (config.offlineOnly || !config.isConfigured) {
            _state.update { it.copy(saveMixFailed = NotSaved.FAILED) }
            return Result.failure(IllegalStateException("Connect to your server to update Living Mixes."))
        }
        val cleanTitle = title.trim()
        if (cleanTitle.isEmpty()) {
            return Result.failure(IllegalArgumentException("Give your mix a name first."))
        }
        val isDraftCopy = existing.slug.isBlank()
        val hasTrigger = hourWindow != null ||
            daysOfWeek.isNotEmpty() ||
            weatherConditions.isNotEmpty() ||
            existing.calendarWindow != null
        val cleanAccent = accent?.trim()?.takeIf { it.isNotEmpty() }
        val updatedRules = when {
            existing.selectionRules != null -> existing.selectionRules.copy(accent = cleanAccent)
            cleanAccent != null -> MixSelectionRulesUi(accent = cleanAccent)
            else -> null
        }
        val upsertReq = UpsertContextualMixRequestUi(
            slug = existing.slug,
            kind = if (isDraftCopy && existing.kind == "rolling") "moment" else existing.kind,
            customName = cleanTitle,
            customDescription = subtitle?.trim()?.takeIf { it.isNotEmpty() },
            global = !isDraftCopy && existing.ownerUserId == null,
            enabled = if (isDraftCopy) true else existing.enabled,
            themeTags = existing.themeTags,
            internationalQueries = existing.internationalQueries,
            calendarWindow = existing.calendarWindow,
            hourWindow = hourWindow,
            daysOfWeek = daysOfWeek,
            weatherConditions = weatherConditions,
            alwaysSurfaced = !hasTrigger,
            countries = existing.countries,
            ownedRatio = if (existing.ownedRatio > 0f) existing.ownedRatio else 1.0f,
            defaultLocalRatio = existing.defaultLocalRatio,
            excludeFromCoreTaste = existing.excludeFromCoreTaste,
            offlinePriority = existing.offlinePriority,
            targetTracks = existing.targetTracks.coerceIn(5, 200),
            syncToNavidrome = if (isDraftCopy) false else existing.syncToNavidrome,
            selectionRules = updatedRules,
        )
        _state.update { it.copy(saveMixInFlight = true, saveMixFailed = null) }
        val result = apiClient.upsertContextualMixDefinition(config, upsertReq)
        result.fold(
            onSuccess = { saved ->
                _state.update { st ->
                    val updatedList = if (st.mixDefinitions.any { it.slug == saved.slug }) {
                        st.mixDefinitions.map { if (it.slug == saved.slug) saved else it }
                    } else {
                        listOf(saved) + st.mixDefinitions
                    }
                    st.copy(
                        mixDefinitions = updatedList,
                        editingMix = null,
                        tuningMix = if (st.tuningMix?.slug == saved.slug) null else st.tuningMix,
                        showSaveMixSheet = false,
                        saveMixInFlight = false,
                        saveMixFailed = null,
                    )
                }
                onMixesMutated()
            },
            onFailure = { err ->
                if (err is CancellationException) throw err
                android.util.Log.w("SoulbeetMood", "Could not save a Living Mix", err)
                _state.update {
                    it.copy(
                        saveMixInFlight = false,
                        saveMixFailed = NotSaved.of(err),
                    )
                }
            },
        )
        return result
    }

    /**
     * Opens [SaveLivingMixSheet] with an unsaved draft copy of [source] so no orphan mix is
     * created on the server unless the listener confirms.
     */
    fun duplicateBuiltInMix(source: ContextualMixDefinitionUi) {
        val draft = ContextualMixDefinitionUi(
            slug = "",
            ownerUserId = null,
            kind = if (source.kind == "rolling") "moment" else source.kind,
            i18nKey = "",
            customName = "${source.displayTitle} (Custom)",
            customDescription = source.displayDescription,
            builtIn = false,
            enabled = true,
            themeTags = source.themeTags,
            internationalQueries = source.internationalQueries,
            calendarWindow = source.calendarWindow,
            hourWindow = source.hourWindow,
            daysOfWeek = source.daysOfWeek,
            weatherConditions = source.weatherConditions,
            alwaysSurfaced = source.alwaysSurfaced,
            countries = source.countries,
            ownedRatio = if (source.ownedRatio > 0f) source.ownedRatio else 1.0f,
            defaultLocalRatio = source.defaultLocalRatio,
            excludeFromCoreTaste = source.excludeFromCoreTaste,
            offlinePriority = source.offlinePriority,
            targetTracks = source.targetTracks.coerceIn(5, 200),
            syncToNavidrome = false,
            selectionRules = source.selectionRules,
        )
        _state.update {
            it.copy(
                showSaveMixSheet = false,
                editingMix = draft,
                saveMixFailed = null,
            )
        }
    }

    suspend fun toggleMixEnabled(
        config: PersistedAppConfig,
        mix: ContextualMixDefinitionUi,
        enabled: Boolean,
    ): Result<ContextualMixDefinitionUi> {
        if (config.offlineOnly || !config.isConfigured) {
            return Result.failure(IllegalStateException("Connect to your server to update Living Mixes."))
        }
        val previous = mix.enabled
        _state.update { st ->
            st.copy(
                mutatingMixSlugs = st.mutatingMixSlugs + mix.slug,
                mixDefinitions = st.mixDefinitions.map {
                    if (it.slug == mix.slug) it.copy(enabled = enabled) else it
                },
            )
        }
        val result = apiClient.setContextualMixEnabled(config, mix.slug, enabled)
        result.fold(
            onSuccess = { updated ->
                _state.update { st ->
                    st.copy(
                        mutatingMixSlugs = st.mutatingMixSlugs - mix.slug,
                        mixDefinitions = st.mixDefinitions.map {
                            if (it.slug == updated.slug) updated else it
                        },
                    )
                }
                onMixesMutated()
            },
            onFailure = { err ->
                if (err is CancellationException) throw err
                _state.update { st ->
                    st.copy(
                        mutatingMixSlugs = st.mutatingMixSlugs - mix.slug,
                        mixDefinitions = st.mixDefinitions.map {
                            if (it.slug == mix.slug) it.copy(enabled = previous) else it
                        },
                    )
                }
            },
        )
        return result
    }

    suspend fun deleteLivingMix(
        config: PersistedAppConfig,
        mix: ContextualMixDefinitionUi,
    ): Result<Unit> {
        if (config.offlineOnly || !config.isConfigured) {
            return Result.failure(IllegalStateException("Connect to your server to delete Living Mixes."))
        }
        _state.update { it.copy(mutatingMixSlugs = it.mutatingMixSlugs + mix.slug) }
        val result = apiClient.deleteContextualMixDefinition(config, mix.slug)
        result.fold(
            onSuccess = {
                _state.update { st ->
                    st.copy(
                        mutatingMixSlugs = st.mutatingMixSlugs - mix.slug,
                        mixDefinitions = st.mixDefinitions.filterNot { it.slug == mix.slug },
                    )
                }
                onMixesMutated()
            },
            onFailure = { err ->
                if (err is CancellationException) throw err
                _state.update { it.copy(mutatingMixSlugs = it.mutatingMixSlugs - mix.slug) }
            },
        )
        return result
    }

    // --- Track Sound Profile (Online + Offline client-core Fallback) ---

    fun openTrackSoundProfile(seed: TrackSoundSeedUi, config: PersistedAppConfig) {
        val reqId = soundProfileReqSeq.incrementAndGet()
        soundProfileJob?.cancel()
        _state.update {
            it.copy(
                soundSheetSeed = seed,
                soundProfile = null,
                soundProfileLoading = true,
                soundProfileOfflineFallback = false,
                soundProfileError = null,
            )
        }
        soundProfileJob = scope.launch {
            val tryOnline = !config.offlineOnly && config.isConfigured
            if (tryOnline) {
                val online = apiClient.fetchTrackSoundProfile(config, seed.songId, limit = SIMILAR_TRACK_LIMIT)
                if (reqId != soundProfileReqSeq.get()) return@launch
                if (online.isSuccess) {
                    _state.update {
                        it.copy(
                            soundProfile = online.getOrNull(),
                            soundProfileLoading = false,
                            soundProfileOfflineFallback = false,
                            soundProfileError = null,
                        )
                    }
                    return@launch
                }
            }

            // Automatic offline / unreachable fallback powered by client-core's local library & neighbor graph.
            val offline = runCatching {
                offlineSoundProfileProvider(seed.songId, SIMILAR_TRACK_LIMIT)
            }.getOrNull()
            if (reqId != soundProfileReqSeq.get()) return@launch

            if (offline != null) {
                _state.update {
                    it.copy(
                        soundProfile = offline,
                        soundProfileLoading = false,
                        soundProfileOfflineFallback = true,
                        soundProfileError = null,
                    )
                }
            } else {
                _state.update {
                    it.copy(
                        soundProfile = null,
                        soundProfileLoading = false,
                        soundProfileOfflineFallback = config.offlineOnly,
                        soundProfileError = if (config.offlineOnly) {
                            "No saved sound matches for this song while offline."
                        } else {
                            "Could not load sound profile for this track."
                        },
                    )
                }
            }
        }
    }

    fun dismissTrackSoundSheet() {
        soundProfileReqSeq.incrementAndGet()
        soundProfileJob?.cancel()
        _state.update {
            it.copy(
                soundSheetSeed = null,
                soundProfileLoading = false,
                soundProfileError = null,
            )
        }
    }

    // --- Your Sound Portrait ---

    fun loadYourSoundPortrait(config: PersistedAppConfig, force: Boolean = false) {
        if (!force && _state.value.portrait != null && !config.offlineOnly) return
        if (config.offlineOnly || !config.isConfigured) {
            _state.update {
                it.copy(
                    portraitLoading = false,
                    portraitError = null,
                )
            }
            return
        }
        portraitJob?.cancel()
        portraitJob = scope.launch {
            _state.update {
                it.copy(
                    portraitLoading = true,
                    portraitError = null,
                )
            }
            apiClient.fetchYourSoundPortrait(config).fold(
                onSuccess = { portrait ->
                    _state.update {
                        it.copy(
                            portrait = portrait,
                            portraitLoading = false,
                            portraitError = null,
                        )
                    }
                },
                onFailure = { err ->
                    if (err is CancellationException) throw err
                    _state.update {
                        it.copy(
                            portraitLoading = false,
                            portraitError = err.localizedMessage ?: "Could not load Your Sound portrait",
                        )
                    }
                },
            )
        }
    }

    fun resetForLogout() {
        previewReqSeq.incrementAndGet()
        soundProfileReqSeq.incrementAndGet()
        previewJob?.cancel()
        soundProfileJob?.cancel()
        capabilitiesJob?.cancel()
        mixDefsJob?.cancel()
        portraitJob?.cancel()
        connectedTo = null
        moodLibrary = null
        moodStarts++
        _state.value = VibeStudioUiState()
    }

    companion object {
        const val DEFAULT_PREVIEW_DEBOUNCE_MS = 140L
        const val PREVIEW_TRACK_LIMIT = 6
        const val SIMILAR_TRACK_LIMIT = 8

        /**
         * Builds an offline [TrackSoundProfileUi] directly from `client-core`'s local SQLite
         * library and synced neighbor graph (`core.getTrack` + `core.endlessNext` in tight mode).
         * Respects `offlineOnly` cache filtering and locally dropped tracks automatically.
         */
        suspend fun loadOfflineTrackSoundProfile(
            core: CoreClient?,
            songId: String,
            limit: Int = SIMILAR_TRACK_LIMIT,
        ): TrackSoundProfileUi? = withContext(Dispatchers.IO) {
            if (core == null || songId.isBlank()) return@withContext null
            val seedTrack: FfiTrack? = runCatching { core.getTrack(songId) }.getOrNull()
            val endlessResp = runCatching {
                core.endlessNext(
                    FfiEndlessRequest(
                        recentPlayedIds = listOf(songId),
                        recentSkippedIds = emptyList(),
                        excludeSongIds = listOf(songId),
                        feel = FfiEndlessFeel.TIGHT,
                        count = limit.coerceIn(1, 20).toUInt(),
                        includeDiscovery = false,
                    ),
                )
            }.getOrNull()

            val similarTracks = endlessResp?.tracks
                .orEmpty()
                .filter { it.songId != songId }
                .take(limit)
                .map { et ->
                    SimilarLibraryTrackUi(
                        songId = et.songId,
                        title = et.title,
                        artist = et.artist,
                        album = et.album,
                        coverArtId = et.coverArtId ?: et.songId,
                        durationSecs = et.duration.takeIf { it > 0L },
                        rating = et.rating.toInt(),
                        starred = et.starred,
                        matchReason = sanitizeMatchReason(et.reasonLabel),
                    )
                }

            val seedStyles = seedTrack?.genre
                ?.split(',', ';', '/')
                ?.map { it.trim() }
                ?.filter { it.isNotEmpty() }
                ?.distinct()
                ?.take(3)
                .orEmpty()

            val seedTags = buildList {
                seedTrack?.year?.takeIf { it in 1900L..2100L }?.let { yr ->
                    val decade = (yr / 10L) * 10L
                    add("${decade}s")
                }
                if (seedTrack?.starred == true) {
                    add("Favorite")
                }
            }

            if (seedTrack == null && similarTracks.isEmpty()) {
                return@withContext null
            }

            val localAudioAvailable = runCatching { core.isSonicAvailable() }.getOrDefault(false)
            TrackSoundProfileUi(
                songId = songId,
                tier = if (localAudioAvailable) AudioAnalysisTierUi.BASIC_AUDIO else AudioAnalysisTierUi.LIBRARY_ONLY,
                hasAudioProfile = false,
                characterTags = seedTags,
                styles = seedStyles,
                similarTracks = similarTracks,
            )
        }
    }
}
