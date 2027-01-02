package org.soulbeet.app.data

/** The most songs one mix starts with. */
internal const val MOOD_PLAY_LIMIT = 50

/** Why the filters on screen have no answer. */
enum class NoAnswer {
    /** It was asked and nothing useful came back. Trying again can mend that. */
    FAILED,
    SIGNED_OUT,
    OFFLINE_ONLY,
    NO_SERVER,
    ;

    /** Whether asking once more can bring an answer. */
    val canRetry: Boolean get() = this == FAILED || this == SIGNED_OUT

    internal companion object {
        fun of(error: Throwable?): NoAnswer = if ((error as? HttpRefusal)?.status == 401) SIGNED_OUT else FAILED
    }
}

/** What keeps everybody from being asked about a mood, if anything does. */
fun PersistedAppConfig.moodTrouble(): NoAnswer? = when {
    offlineOnly -> NoAnswer.OFFLINE_ONLY
    !isConfigured -> NoAnswer.NO_SERVER
    else -> null
}

/** Everything the listener can be told about the mix they are shaping. */
sealed interface MoodStage {
    /** Nothing is known yet. */
    data object Checking : MoodStage

    /** The very first answer did not arrive. */
    data class FirstFailed(val why: NoAnswer) : MoodStage

    /** The filters changed and their answer is on the way. */
    data class Updating(val last: Int) : MoodStage

    /** The filters have no answer, only older ones had. */
    data class Stale(val last: Int, val why: NoAnswer) : MoodStage

    data class Match(val count: Int, val total: Int) : MoodStage

    data object NoMatch : MoodStage

    /** There is no song to mix, whatever the filters say. */
    data object EmptyLibrary : MoodStage

    /** Only a settled, positive count can be played, saved or sampled. */
    val playable: Boolean get() = this is Match

    /** Why there is no answer, if there is none. */
    val trouble: NoAnswer? get() = when (this) {
        is FirstFailed -> why
        is Stale -> why
        else -> null
    }

    /** Whether pressing play on a mood can start anything. */
    val moodsCanStart: Boolean get() = this != EmptyLibrary && trouble?.canRetry != false
}

/**
 * The last answer and the filters it belongs to. A count is only ever shown for the filters it was
 * asked for.
 */
data class MoodPreview(
    val asked: VibeFilterUi? = null,
    val response: VibePreviewResponseUi? = null,
    val failed: Pair<VibeFilterUi, NoAnswer>? = null,
    val pending: Boolean = false,
    val outdated: Boolean = false,
) {
    /** How many songs the library has, whatever the filters say. Nothing for an empty one, which can have songs by now. */
    val librarySongs: Int? get() = response?.eligibleTotal?.takeIf { it > 0 }

    fun asking() = copy(pending = true, failed = null)

    fun unanswered(filter: VibeFilterUi, why: NoAnswer) = copy(pending = false, failed = filter to why)

    /** The connection went away: the last answer is history. */
    fun interrupted() = copy(pending = false, failed = null, outdated = true)

    /** [trouble] is what keeps everybody from being asked, if anything does. */
    fun stage(filter: VibeFilterUi, trouble: NoAnswer?): MoodStage {
        val why = trouble ?: failed?.takeIf { (asked, _) -> !pending && asked == filter }?.second
        val last = response?.matchingCount ?: return if (why == null) MoodStage.Checking else MoodStage.FirstFailed(why)
        return when {
            why != null -> MoodStage.Stale(last, why)
            pending || outdated || asked != filter -> MoodStage.Updating(last)
            response.eligibleTotal == 0 -> MoodStage.EmptyLibrary
            last == 0 -> MoodStage.NoMatch
            else -> MoodStage.Match(last, response.eligibleTotal)
        }
    }
}

/** A mix on its way, and the card it was started with. Without one it was Play mix. */
data class StartingMood(val filter: VibeFilterUi, val card: String? = null) {
    val byPlayMix get() = card == null
}

/** Why a Living Mix was not saved. */
enum class NotSaved {
    /** The server takes no mix like this, however often it is sent. */
    REFUSED,
    FAILED,
    ;

    internal companion object {
        fun of(error: Throwable): NotSaved =
            if ((error as? HttpRefusal)?.code == "invalid_input") REFUSED else FAILED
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
