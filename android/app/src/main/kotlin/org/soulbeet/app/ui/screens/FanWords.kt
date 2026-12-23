package org.soulbeet.app.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import org.soulbeet.app.R
import java.util.Locale

/** How many fans, in words, and the number without them. */
internal class FanWords(val whole: String, val number: String)

@Composable
internal fun fanWords(count: ULong?): FanWords? {
    if (count == null || count == 0uL) return null
    val (unit, letter, words) = when {
        count >= 1_000_000uL -> Triple(1_000_000.0, "M", R.string.search_fans_m)
        count >= 1_000uL -> Triple(1_000.0, "K", R.string.search_fans_k)
        else -> {
            val whole = count.toInt()
            return FanWords(pluralStringResource(R.plurals.search_fans_count, whole, whole), "$whole")
        }
    }
    val number = String.format(Locale.getDefault(), "%.1f", count.toDouble() / unit).removeSuffix(".0").removeSuffix(",0")
    return FanWords(stringResource(words, number), number + letter)
}
