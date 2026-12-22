package org.soulbeet.app.data

import org.soulbeet.app.AppUiState
import org.soulbeet.core.FfiFreshness

/** Whether a complete list came at all. Only then is an empty one a fact about the server. */
internal val FfiFreshness.hasList: Boolean get() = this == FfiFreshness.LIVE || this == FfiFreshness.STALE

/** Whether anything on the list may be changed. */
internal val FfiFreshness.allowsChanges: Boolean get() = this == FfiFreshness.LIVE

/** Nobody asks for a list in Offline Only. Before the first word of the core, it is on its way. */
internal val AppUiState.listFreshness: FfiFreshness
    get() = if (config.offlineOnly) FfiFreshness.OFF else transferSnapshot?.freshness ?: FfiFreshness.ASKING
