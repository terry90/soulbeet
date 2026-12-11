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
    val capabilitiesError: String? = null,
    val filter: VibeFilterUi = VibeFilterUi(),
    val activePresetId: String? = null,
    val tuningMix: ContextualMixDefinitionUi? = null,
    val preview: VibePreviewResponseUi? = null,
    val previewLoading: Boolean = false,
    val previewError: String? = null,
    val playNowLoading: Boolean = false,
    val showSaveMixSheet: Boolean = false,
    val editingMix: ContextualMixDefinitionUi? = null,
    val saveMixInFlight: Boolean = false,
    val saveMixError: String? = null,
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
    val portraitOffline: Boolean = false,
) {
    val effectiveTier: AudioAnalysisTierUi
        get() = preview?.tier ?: capabilities?.tier ?: AudioAnalysisTierUi.LIBRARY_ONLY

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
    private var soundProfileJob: Job? = null
    private var capabilitiesJob: Job? = null
    private var mixDefsJob: Job? = null
    private var portraitJob: Job? = null

    fun selectDiscoverMode(mode: DiscoverStudioMode, config: PersistedAppConfig) {
        _state.update { it.copy(discoverMode = mode) }
        when (mode) {
            DiscoverStudioMode.FOR_YOU -> Unit
            DiscoverStudioMode.PLAY_A_MOOD -> {
                if (_state.value.capabilities == null && !_state.value.capabilitiesLoading) {
                    loadCapabilities(config)
                }
                if (_state.value.preview == null && !_state.value.previewLoading) {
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

    fun loadCapabilities(config: PersistedAppConfig, force: Boolean = false) {
        if (!force && _state.value.capabilities != null) return
        if (config.offlineOnly || !config.isConfigured) {
            _state.update {
                it.copy(
                    capabilities = it.capabilities ?: VibeCapabilitiesUi(
                        tier = AudioAnalysisTierUi.LIBRARY_ONLY,
                        statusNote = "Connect to your server to explore moods across your library.",
                    ),
                    capabilitiesLoading = false,
                    capabilitiesError = null,
                )
            }
            return
        }
        capabilitiesJob?.cancel()
        capabilitiesJob = scope.launch {
            _state.update { it.copy(capabilitiesLoading = true, capabilitiesError = null) }
            apiClient.fetchVibeCapabilities(config).fold(
                onSuccess = { caps ->
                    _state.update {
                        it.copy(
                            capabilities = caps,
                            capabilitiesLoading = false,
                            capabilitiesError = null,
                        )
                    }
                },
                onFailure = { err ->
                    if (err is CancellationException) throw err
                    _state.update {
                        it.copy(
                            capabilitiesLoading = false,
                            capabilitiesError = err.localizedMessage ?: "Could not load mood options",
                        )
                    }
                },
            )
        }
    }

    fun updateFilter(
        filter: VibeFilterUi,
        config: PersistedAppConfig,
        activePresetId: String? = null,
        immediate: Boolean = false,
    ) {
        _state.update {
            it.copy(
                filter = filter,
                activePresetId = activePresetId,
                previewError = null,
            )
        }
        requestPreview(config, filter, immediate = immediate)
    }

    fun applyPreset(preset: VibePresetUi, config: PersistedAppConfig) {
        _state.update { it.copy(tuningMix = null) }
        updateFilter(
            filter = preset.filter,
            config = config,
            activePresetId = preset.id,
            immediate = true,
        )
    }

    fun resetFilter(config: PersistedAppConfig) {
        _state.update { it.copy(tuningMix = null) }
        updateFilter(
            filter = VibeFilterUi(),
            config = config,
            activePresetId = null,
            immediate = true,
        )
    }

    fun clearTuningMix() {
        _state.update { it.copy(tuningMix = null) }
    }

    fun jumpToEra(startYear: Int, endYear: Int, config: PersistedAppConfig) {
        val nextFilter = VibeFilterUi(yearRange = startYear to endYear)
        _state.update {
            it.copy(
                discoverMode = DiscoverStudioMode.PLAY_A_MOOD,
                filter = nextFilter,
                activePresetId = null,
                tuningMix = null,
                previewError = null,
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
                activePresetId = null,
                tuningMix = null,
                previewError = null,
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
                activePresetId = null,
                tuningMix = mix,
                previewError = null,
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
        val reqId = previewReqSeq.incrementAndGet()
        previewJob?.cancel()
        if (config.offlineOnly || !config.isConfigured) {
            _state.update {
                it.copy(
                    previewLoading = false,
                    previewError = "Connect to your server to preview moods.",
                )
            }
            return
        }
        previewJob = scope.launch {
            _state.update { it.copy(previewLoading = true, previewError = null) }
            if (!immediate && previewDebounceMs > 0L) {
                delay(previewDebounceMs)
            }
            if (reqId != previewReqSeq.get()) return@launch
            apiClient.previewVibeMix(
                config = config,
                filter = filter,
                limit = PREVIEW_TRACK_LIMIT,
                shuffleSeed = null,
            ).fold(
                onSuccess = { response ->
                    if (reqId != previewReqSeq.get()) return@fold
                    _state.update {
                        it.copy(
                            preview = response,
                            previewLoading = false,
                            previewError = null,
                        )
                    }
                },
                onFailure = { err ->
                    if (err is CancellationException) throw err
                    if (reqId != previewReqSeq.get()) return@fold
                    _state.update {
                        it.copy(
                            previewLoading = false,
                            previewError = err.localizedMessage ?: "Could not preview matching songs",
                        )
                    }
                },
            )
        }
    }

    suspend fun fetchPlayNowTracks(
        config: PersistedAppConfig,
        overrideFilter: VibeFilterUi? = null,
        overrideTitle: String? = null,
    ): Result<Pair<String, List<ContextualMixTrackUi>>> {
        if (config.offlineOnly || !config.isConfigured) {
            return Result.failure(IllegalStateException("Connect to your server to start a mood session."))
        }
        val activeFilter = overrideFilter ?: _state.value.filter
        val seed = shuffleSeedCounter.incrementAndGet()
        _state.update { it.copy(playNowLoading = true) }
        return try {
            apiClient.previewVibeMix(
                config = config,
                filter = activeFilter,
                limit = PLAY_NOW_TRACK_LIMIT,
                shuffleSeed = seed,
            ).map { resp ->
                val title = overrideTitle?.takeIf { it.isNotBlank() }
                    ?: _state.value.activePresetId?.let { presetId ->
                        _state.value.capabilities?.presets?.firstOrNull { it.id == presetId }?.title
                    }
                    ?: resp.generatedTitle.ifBlank { activeFilter.suggestedTitle() }
                title to resp.tracks
            }
        } finally {
            _state.update { it.copy(playNowLoading = false) }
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
                    saveMixError = null,
                )
            } else {
                st.copy(
                    showSaveMixSheet = true,
                    editingMix = null,
                    saveMixError = null,
                )
            }
        }
    }

    fun openEditMixSheet(mix: ContextualMixDefinitionUi) {
        _state.update {
            it.copy(
                showSaveMixSheet = false,
                editingMix = mix,
                saveMixError = null,
            )
        }
    }

    fun dismissMixEditor() {
        if (_state.value.saveMixInFlight) return
        _state.update {
            it.copy(
                showSaveMixSheet = false,
                editingMix = null,
                saveMixError = null,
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
            return Result.failure(IllegalStateException("Connect to your server to save a Living Mix."))
        }
        _state.update { it.copy(saveMixInFlight = true, saveMixError = null) }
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
                        saveMixError = null,
                    )
                }
                onMixesMutated()
            },
            onFailure = { err ->
                if (err is CancellationException) throw err
                _state.update {
                    it.copy(
                        saveMixInFlight = false,
                        saveMixError = err.localizedMessage ?: "Could not save Living Mix",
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
        _state.update { it.copy(saveMixInFlight = true, saveMixError = null) }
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
                        saveMixError = null,
                    )
                }
                onMixesMutated()
            },
            onFailure = { err ->
                if (err is CancellationException) throw err
                _state.update {
                    it.copy(
                        saveMixInFlight = false,
                        saveMixError = err.localizedMessage ?: "Could not update Living Mix",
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
                saveMixError = null,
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
                    portraitOffline = true,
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
                    portraitOffline = false,
                    portraitError = null,
                )
            }
            apiClient.fetchYourSoundPortrait(config).fold(
                onSuccess = { portrait ->
                    _state.update {
                        it.copy(
                            portrait = portrait,
                            portraitLoading = false,
                            portraitOffline = false,
                            portraitError = null,
                        )
                    }
                },
                onFailure = { err ->
                    if (err is CancellationException) throw err
                    _state.update {
                        it.copy(
                            portraitLoading = false,
                            portraitOffline = false,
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
        _state.value = VibeStudioUiState()
    }

    companion object {
        const val DEFAULT_PREVIEW_DEBOUNCE_MS = 140L
        const val PREVIEW_TRACK_LIMIT = 6
        const val PLAY_NOW_TRACK_LIMIT = 50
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
