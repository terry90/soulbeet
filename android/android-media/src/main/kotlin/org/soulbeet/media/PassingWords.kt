package org.soulbeet.media

import android.os.Handler
import android.os.Looper

/** Words in the artist's place for a moment. The lock screen and the open notifications hide a toast. */
internal class PassingWords(private val onChange: () -> Unit) {
    private val main = Handler(Looper.getMainLooper())
    private val end = Runnable(::forget)

    var text: String? = null
        private set

    fun say(words: String) {
        main.removeCallbacks(end)
        text = words
        onChange()
        main.postDelayed(end, SHOWN_MS)
    }

    fun forget() {
        main.removeCallbacks(end)
        if (text == null) return
        text = null
        onChange()
    }

    companion object {
        const val SHOWN_MS = 4_000L
    }
}
