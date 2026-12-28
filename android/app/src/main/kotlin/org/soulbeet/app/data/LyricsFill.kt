package org.soulbeet.app.data

/**
 * How the line being sung fills with colour: each word in reading direction as it is sung. The web
 * and desktop players follow the same rules in `ui/src/components/studio/lyrics_fill.rs`.
 */
data class LyricFill(val words: List<Word>) {
    val endMs = words.maxOf { it.fromMs + it.durationMs }

    /** The characters from [start] to [end] of the line, sung from [fromMs] on. */
    data class Word(val start: Int, val end: Int, val fromMs: Long, val durationMs: Long)

    companion object {
        /** The fill of [line], or null where only the line is timed: it is lit as a whole. */
        fun of(line: LyricLine, nextStartMs: Long?): LyricFill? {
            val lineStart = line.startMs ?: return null
            if (line.words.isEmpty() || line.text.isEmpty()) return null
            val sung = line.words.joinToString("") { it.text }
            if (sung.trim() != line.text) return null
            var at = -(sung.length - sung.trimStart().length)
            val words = line.words.mapIndexedNotNull { i, word ->
                val from = at.coerceIn(0, line.text.length)
                at += word.text.length
                val to = at.coerceIn(0, line.text.length)
                if (from == to) return@mapIndexedNotNull null
                val begin = maxOf(word.startMs, lineStart)
                val natural = begin + 120L * weight(word.text)
                val end = word.endMs
                    ?: line.words.getOrNull(i + 1)?.startMs
                    ?: minOf(natural, nextStartMs ?: natural)
                Word(from, to, begin, (end - begin).coerceAtLeast(60L))
            }
            return LyricFill(words)
        }

        private fun weight(word: String): Int = word.count(Char::isLetterOrDigit).coerceAtLeast(1) + 1
    }
}
