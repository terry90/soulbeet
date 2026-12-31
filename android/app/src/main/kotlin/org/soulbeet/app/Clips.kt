package org.soulbeet.app

import android.app.LocaleManager
import android.content.Context
import android.content.res.Resources
import android.os.Build
import android.os.SystemClock
import java.util.Locale
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.core.FfiClipAttempts
import org.soulbeet.core.FfiClipNext
import org.soulbeet.core.FfiClipPhase
import org.soulbeet.core.FfiClipReport
import org.soulbeet.core.FfiClipRows
import org.soulbeet.core.FfiClipStep
import org.soulbeet.core.FfiRowClip
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.ClipOverMusic
import org.soulbeet.media.ClipSound

/** The Music view of Search among the views with previews. A page of the catalog has its turn, from 1 on. */
internal const val MUSIC_RESULTS = 0L

/** The music of this phone, as far as a preview touches it. */
interface ClipMusic {
    /** It plays, or loads to play. */
    val isUnderWay: Boolean
    /** Others who control the music have to know. */
    var clip: ClipOverMusic
    fun hold()
    fun goOn()
}

/** The preview that was tapped last, until it is over. */
data class LiveClip(
    val key: String,
    val phase: FfiClipPhase,
    /** When it began to sound. */
    val sinceMs: Long? = null,
    val lengthMs: Long = 0L,
    /** The album it is from, when that is another edition than the row shows. */
    val otherEdition: String? = null,
)

/** What is known of the preview of a row. */
data class RowClip(val state: FfiRowClip, val otherEdition: String?)

data class ClipsUi(
    /** By view, then by catalog key. */
    val rows: Map<Long, Map<String, RowClip>> = emptyMap(),
    val live: LiveClip? = null,
)

/**
 * The previews of songs that are not in the library. The rules are in the core. Here they meet the
 * pages, the server, the player and the clock. Main thread only.
 */
class Clips internal constructor(
    private val scope: CoroutineScope,
    private val dispatcher: () -> CoroutineDispatcher,
    private val core: () -> CoreClient?,
    private val sound: () -> ClipSound,
    private val music: () -> ClipMusic,
    private val region: () -> String?,
    private val clock: () -> Long = SystemClock::elapsedRealtime,
) {
    private val state = MutableStateFlow(ClipsUi())
    val ui: StateFlow<ClipsUi> = state.asStateFlow()
    val now: Long get() = clock()

    private class View(val rows: FfiClipRows, var listed: Set<String> = emptySet())

    // Loads the core, which nobody needs before the first tap.
    private val attempts by lazy(LazyThreadSafetyMode.NONE) { FfiClipAttempts() }
    private val views = HashMap<Long, View>()
    private var front: Long? = null
    private var isSeen = true
    private var isOffline = false
    private var waiting: Job? = null
    private var ticking: Job? = null

    private val time: ULong get() = now.toULong()

    /** The music is silent for a preview only, and goes on after it. */
    val holdsMusic: Boolean get() = music().clip == ClipOverMusic.HOLDS

    /** The view that lies on top. Null when it is none of those with previews, or something covers it. */
    fun show(view: Long?) {
        if (view == front) return
        leave()
        front = view
        askNext(view)
    }

    /**
     * The songs that [view] lists now and the library does not have. It is settled once they are
     * those of its [words], or of a page without words.
     */
    fun list(view: Long, words: String?, isSettled: Boolean, keys: Set<String>) {
        val at = views.getOrPut(view) { View(FfiClipRows(region()).also { it.setOffline(isOffline) }) }
        at.listed = keys
        if (isSettled) at.rows.settle(words, time) else at.rows.unsettle()
        // Its button is gone.
        state.value.live?.let { if (view == front && it.key !in keys) leave() }
        showRows(view, at)
        askNext(view)
    }

    /** The songs of [list] that can be seen now. */
    fun see(view: Long, keys: List<String>) {
        views[view]?.rows?.see(keys, time)
        askNext(view)
    }

    fun tap(view: Long, key: String) {
        if (state.value.live?.key == key) return leave()
        val clip = views[view]?.rows?.clip(key) ?: return
        clip.use {
            val steps = attempts.tap(key, it.seconds(), music().isUnderWay, time)
            val live = LiveClip(
                key, FfiClipPhase.STARTING, lengthMs = it.seconds().toLong() * 1_000, otherEdition = it.otherEdition(),
            )
            state.update { ui -> ui.copy(live = live) }
            run(steps, it.address())
        }
    }

    /** The listener turned away from the preview. The music goes on. */
    fun leave() = end { attempts.leave() }

    /** Something else happened to the music, which stays as that left it. */
    fun cut() = end { attempts.cut() }

    private fun end(steps: () -> List<FfiClipStep>) {
        if (state.value.live != null) run(steps())
    }

    fun setOffline(offline: Boolean) {
        if (offline == isOffline) return
        isOffline = offline
        if (offline) leave()
        views.forEach { (view, at) ->
            at.rows.setOffline(offline)
            showRows(view, at)
        }
        askNext(front)
    }

    /** The app is out of sight. */
    fun putAway() {
        isSeen = false
        waiting?.cancel()
        leave()
    }

    fun comeBack() {
        isSeen = true
        askNext(front)
    }

    /** The page is closed. */
    fun forget(view: Long) {
        views.remove(view)?.rows?.close()
        state.update { it.copy(rows = it.rows - view) }
    }

    /** Nothing of this account is known any more. */
    fun clear() {
        cut()
        waiting?.cancel()
        views.keys.toList().forEach(::forget)
    }

    private fun showRows(view: Long, at: View) {
        val rows = at.listed.associateWith { key ->
            RowClip(at.rows.state(key), at.rows.clip(key)?.use { it.otherEdition() })
        }
        state.update { it.copy(rows = it.rows + (view to rows)) }
    }

    private fun askNext(view: Long?) {
        if (view != front) return
        waiting?.cancel()
        val at = views[view] ?: return
        if (view == null || !isSeen) return
        when (val next = at.rows.next(time)) {
            is FfiClipNext.Ask -> scope.launch {
                val answer = try {
                    withContext(dispatcher()) { core()?.findClips(next.ask) }
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    null
                }
                if (views[view] !== at) return@launch
                at.rows.answered(next.number, answer, time)
                showRows(view, at)
                askNext(view)
            }
            is FfiClipNext.Wait -> waiting = scope.launch {
                delay(next.ms.toLong())
                askNext(view)
            }
            FfiClipNext.Rest -> Unit
        }
    }

    /** What the player says of an [attempt], and whether that may be heard. */
    private fun hear(attempt: ULong, report: FfiClipReport): Boolean {
        val steps = attempts.report(attempt, report, time)
        run(steps)
        return steps.none { it is FfiClipStep.Stop }
    }

    private fun run(steps: List<FfiClipStep>, address: String = "") {
        val hasNext = steps.any { it is FfiClipStep.Start }
        for (step in steps) {
            when (step) {
                is FfiClipStep.Stop -> sound().stop(step.attempt, hasNext)
                is FfiClipStep.Start -> sound().start(step.attempt, address) { hear(step.attempt, it) }
                FfiClipStep.PauseMusic -> {
                    // First, or somebody else could still resume it.
                    music().clip = ClipOverMusic.HOLDS
                    music().hold()
                }
                is FfiClipStep.Sound -> {
                    if (!holdsMusic) music().clip = ClipOverMusic.SOUNDS
                    sound().sound(step.attempt)
                }
                FfiClipStep.ResumeMusic -> music().goOn()
            }
        }
        showLive()
    }

    private fun showLive() {
        ticking?.cancel()
        state.update { ui ->
            val live = ui.live ?: return@update ui
            val phase = attempts.phase(live.key, time)
            if (phase == FfiClipPhase.IDLE) music().clip = ClipOverMusic.NONE
            ui.copy(
                live = live.copy(
                    phase = phase,
                    sinceMs = if (phase == FfiClipPhase.PLAYING) live.sinceMs ?: now else null,
                ).takeIf { phase != FfiClipPhase.IDLE },
            )
        }
        val wakeMs = attempts.wakeIn(time) ?: return
        ticking = scope.launch {
            delay(wakeMs.toLong())
            run(attempts.tick(time))
        }
    }
}

/** The country in the settings of the phone, whatever language this app speaks. */
internal fun phoneRegion(context: Context): String? {
    val locales = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        context.getSystemService(LocaleManager::class.java).systemLocales
    } else {
        Resources.getSystem().configuration.locales
    }
    return locales[0]?.country?.uppercase(Locale.ROOT)?.takeIf { it.length == 2 }
}
