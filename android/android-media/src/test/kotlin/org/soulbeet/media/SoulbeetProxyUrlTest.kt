package org.soulbeet.media

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** Runs the proxy URL cases the Rust `is_soulbeet_proxy_url` tests also read. */
class SoulbeetProxyUrlTest {

    @Test
    fun isSoulbeetProxyUrlAgreesWithRustOnSharedCases() {
        val cases = sharedCasesFile().readLines().mapIndexedNotNull { index, raw ->
            val line = raw.trim()
            if (line.isEmpty() || line.startsWith("#")) return@mapIndexedNotNull null
            val fields = line.split('\t')
            require(fields.size == 3) { "line ${index + 1}: expected three tab separated fields" }
            val allowed = when (fields[0]) {
                "allow" -> true
                "deny" -> false
                else -> error("line ${index + 1}: unknown expectation ${fields[0]}")
            }
            Triple(index + 1, allowed, fields)
        }
        assertTrue("no proxy URL cases found", cases.isNotEmpty())
        for ((lineNumber, allowed, fields) in cases) {
            assertEquals(
                "line $lineNumber: ${fields[1]} against ${fields[2]}",
                allowed,
                isSoulbeetProxyUrl(fields[1], fields[2]),
            )
        }
    }

    // Gradle runs unit tests from the module directory, so look upward for the repository file.
    private fun sharedCasesFile(): File {
        val start = File(System.getProperty("user.dir")).absoluteFile
        return generateSequence(start) { it.parentFile }
            .map { File(it, CASES_PATH) }
            .firstOrNull { it.isFile }
            ?: error("$CASES_PATH not found above $start")
    }

    private companion object {
        const val CASES_PATH = "lib/client-core/src/fixtures/soulbeet_proxy_url_cases.tsv"
    }
}
