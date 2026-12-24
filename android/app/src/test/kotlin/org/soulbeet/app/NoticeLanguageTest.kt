package org.soulbeet.app

import org.junit.Assert.assertTrue
import org.junit.Test

class NoticeLanguageTest {
    @Test
    fun noNoticeIsWrittenInEnglishInTheCode() {
        val written = Regex("""showNotice\("(Getting|Starting track)|actionStatusMessage = "|-> "Added |else -> "Added """)
        val found = java.io.File("src/main/kotlin").walk()
            .filter { it.extension == "kt" }
            .flatMap { file -> file.readLines().filter { written.containsMatchIn(it) }.map { "${file.name}: ${it.trim()}" } }
            .toList()
        assertTrue(found.joinToString("\n"), found.isEmpty())
    }
}
