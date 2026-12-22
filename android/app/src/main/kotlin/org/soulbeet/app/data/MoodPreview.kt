package org.soulbeet.app.data

/** The most songs one mix starts with. */
internal const val MOOD_PLAY_LIMIT = 50

/** Everything the listener can be told about the mix they are shaping. */
sealed interface MoodStage {
    /** Nothing is known yet. */
    data object Checking : MoodStage

    /** The very first answer did not arrive. */
    data object FirstFailed : MoodStage

    /** The filters changed and their answer is on the way. */
    data class Updating(val last: Int) : MoodStage

    /** The filters have no answer: it failed, or there is no connection. */
    data class Stale(val last: Int) : MoodStage

    data class Match(val count: Int, val total: Int) : MoodStage

    data object NoMatch : MoodStage

    /** Only a settled, positive count can be played, saved or sampled. */
    val playable: Boolean get() = this is Match
}

/**
 * The last answer and the filters it belongs to. A count is only ever shown for the filters it was
 * asked for.
 */
data class MoodPreview(
    val asked: VibeFilterUi? = null,
    val response: VibePreviewResponseUi? = null,
    val failed: VibeFilterUi? = null,
    val pending: Boolean = false,
    val outdated: Boolean = false,
) {
    fun asking() = copy(pending = true, failed = null)

    fun answered(filter: VibeFilterUi, reply: VibePreviewResponseUi?): MoodPreview =
        if (reply == null) copy(pending = false, failed = filter) else MoodPreview(asked = filter, response = reply)

    /** The connection went away: the last answer is history. */
    fun interrupted() = copy(pending = false, failed = null, outdated = true)

    fun stage(filter: VibeFilterUi, online: Boolean): MoodStage {
        val last = response?.matchingCount
            ?: return if (!online || failed == filter) MoodStage.FirstFailed else MoodStage.Checking
        return when {
            !online || (!pending && failed == filter) -> MoodStage.Stale(last)
            pending || outdated || asked != filter -> MoodStage.Updating(last)
            last == 0 -> MoodStage.NoMatch
            else -> MoodStage.Match(last, response.eligibleTotal)
        }
    }
}

/** What became of a press of a play button. */
sealed interface MoodStart {
    data class Play(val preset: VibePresetUi?, val title: String, val tracks: List<ContextualMixTrackUi>) : MoodStart

    /** Nothing matches any more. */
    data object Empty : MoodStart

    data object Failed : MoodStart

    /** The listener has moved on or pressed twice, so the player is left alone. */
    data object Ignored : MoodStart
}

/** The same rules, whatever the order they were chosen in. */
internal fun VibeFilterUi.sameRulesAs(other: VibeFilterUi): Boolean =
    copy(feels = emptyList(), styles = emptyList()) == other.copy(feels = emptyList(), styles = emptyList()) &&
        feels.toSet() == other.feels.toSet() &&
        styles.map { it.lowercase() }.toSet() == other.styles.map { it.lowercase() }.toSet()
