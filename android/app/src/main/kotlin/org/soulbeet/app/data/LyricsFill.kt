package org.soulbeet.app.data

/**
 * How the line being sung fills with colour. The web and desktop players follow the same rules in
 * `ui/src/components/studio/lyrics_fill.rs`.
 */
sealed interface LyricFill {
    /** Each word fills in reading direction as it is sung. */
    data class Words(val words: List<Word>) : LyricFill

    /** Only the start of the line is known, so the whole line fills from top to bottom. */
    data class Sweep(val fromMs: Long, val durationMs: Long) : LyricFill

    /** The characters from [start] to [end] of the line, sung from [fromMs] on. */
    data class Word(val start: Int, val end: Int, val fromMs: Long, val durationMs: Long)

    companion object {
        /** The fill of [line], or null for untimed lines and pauses. */
        fun of(line: LyricLine, nextStartMs: Long?): LyricFill? {
            val start = line.startMs ?: return null
            return words(line, start, nextStartMs)?.let(::Words) ?: sweep(line.text, start, nextStartMs)
        }

        private fun words(line: LyricLine, lineStart: Long, nextStartMs: Long?): List<Word>? {
            val sung = line.words.joinToString("") { it.text }
            if (line.words.isEmpty() || sung.trim() != line.text) return null
            var at = -(sung.length - sung.trimStart().length)
            return line.words.mapIndexedNotNull { i, word ->
                val from = at.coerceAtLeast(0)
                at += word.text.length
                val to = at.coerceIn(from, line.text.length)
                if (from == to) return@mapIndexedNotNull null
                val begin = maxOf(word.startMs, lineStart)
                val natural = begin + 120L * weight(word.text)
                val end = word.endMs
                    ?: line.words.getOrNull(i + 1)?.startMs
                    ?: minOf(natural, nextStartMs ?: natural)
                Word(from, to, begin, (end - begin).coerceAtLeast(60L))
            }
        }

        /** As long as the line likely takes to sing, but never into the next one or across a solo. */
        private fun sweep(text: String, start: Long, nextStartMs: Long?): Sweep? {
            val words = text.split(Regex("\\s+")).filter { it.isNotEmpty() }
            if (words.isEmpty()) return null
            val natural = words.sumOf { weight(it) * 70L + 60L }
            val gap = nextStartMs?.let { (it - start).coerceAtLeast(0L) }
            val duration = if (gap == null) {
                natural
            } else {
                maxOf(natural, minOf(gap * 6 / 10, natural * 17 / 10)).coerceAtMost(maxOf(gap - 150L, 200L))
            }
            return Sweep(start, duration.coerceAtLeast(200L))
        }

        private fun weight(word: String): Int = word.count(Char::isLetterOrDigit).coerceAtLeast(1) + 1
    }
}
