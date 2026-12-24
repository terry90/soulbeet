package org.soulbeet.media

import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiTrack

/** Whether the listener is asked to keep or drop it. A song of a seasonal mix leaves with its season. */
val FfiTrack.waitsForDecision: Boolean get() = isDiscovery && !isSeasonal

val FfiDiscoveryTrack.isSeasonal: Boolean
    get() = !mixSlug.isNullOrBlank() || profileSlug?.startsWith("Seasonal:", ignoreCase = true) == true
