package org.soulbeet.app

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.core.FfiDiscoveryMix
import org.soulbeet.core.FfiDiscoveryMixSettings
import org.soulbeet.corebindings.CoreClient

// Untouched fields follow the server, including changes made while another mix is open.
internal data class MixDraft(val name: String? = null, val count: String? = null, val days: String? = null) {
    val validName get() = name == null || name.trim().run { codePointCount(0, length) in 1..255 }
    val validCount get() = count == null || (count.toIntOrNull() ?: 0) in 1..50
    val validDays get() = days == null || (days.toIntOrNull() ?: 0) in 1..90

    fun applyTo(mix: FfiDiscoveryMix): FfiDiscoveryMix? {
        if (!validName || !validCount || !validDays) return null
        return mix.copy(
            name = name?.trim() ?: mix.name,
            trackCount = count?.toInt()?.toUInt() ?: mix.trackCount,
            days = days?.toInt()?.toUInt() ?: mix.days,
        )
    }
}

internal data class DiscoveryMixState(
    val settings: FfiDiscoveryMixSettings? = null,
    val expanded: String? = null,
    val drafts: Map<String, MixDraft> = emptyMap(),
    val unsupported: Boolean = false,
    val loading: Boolean = false,
    val saving: Boolean = false,
    val failed: Boolean = false,
) {
    val editable get() = settings != null && !loading && !saving && !failed
}

internal class DiscoveryMixEditor(
    private val scope: CoroutineScope,
    private val dispatcher: () -> CoroutineDispatcher,
    private val coreProvider: () -> CoreClient?,
    private val online: () -> Boolean,
) {
    private val current = MutableStateFlow(DiscoveryMixState())
    val state = current.asStateFlow()
    private var job: Job? = null
    private var needsRefresh = true

    fun reset() {
        job?.cancel()
        current.value = DiscoveryMixState()
        needsRefresh = true
    }

    fun invalidate() {
        needsRefresh = true
    }

    fun open() {
        if (needsRefresh) refresh()
    }

    fun refresh() = request(null)

    fun expand(profile: String?) {
        if (!current.value.saving) current.value = current.value.copy(expanded = profile)
    }

    fun edit(profile: String, draft: MixDraft?) {
        val old = current.value
        if (old.saving || old.expanded != profile) return
        current.value = if (draft == null) {
            old.copy(expanded = null, drafts = old.drafts - profile)
        } else {
            old.copy(drafts = old.drafts + (profile to draft))
        }
    }

    fun save(expected: FfiDiscoveryMixSettings, updated: FfiDiscoveryMixSettings, profile: String? = null) {
        val old = current.value
        if (!old.editable || old.settings != expected || expected == updated || updated.mixes.none { it.enabled }) return
        request(updated, profile)
    }

    private fun request(updated: FfiDiscoveryMixSettings?, profile: String? = null) {
        val old = current.value
        if (old.loading || old.saving || !online()) return
        val core = coreProvider()
        if (core == null || core.isOfflineOnly()) {
            current.value = old.copy(failed = true)
            return
        }
        needsRefresh = false
        current.value = old.copy(loading = updated == null, saving = updated != null, failed = false)
        job = scope.launch {
            val result = try {
                withContext(dispatcher()) {
                    if (updated == null) core.discoveryMixSettings()
                    else core.setDiscoveryMixSettings(requireNotNull(old.settings), updated)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // A failed save may have reached the server. Require a fresh read before another write.
                if (coreProvider() !== core) reset()
                else current.value = current.value.copy(loading = false, saving = false, failed = true)
                return@launch
            }
            if (coreProvider() !== core) {
                reset()
                return@launch
            }
            val previous = old.settings
            val sameSession = previous == null ||
                (result != null && previous.sessionId == result.sessionId && previous.userId == result.userId)
            val latest = if (sameSession) current.value else DiscoveryMixState()
            current.value = latest.copy(
                settings = result,
                unsupported = result == null,
                expanded = latest.expanded.takeUnless { it == profile },
                drafts = if (profile == null) latest.drafts else latest.drafts - profile,
                loading = false,
                saving = false,
            )
        }
    }
}
