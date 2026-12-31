package org.soulbeet.app.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.stringResource
import org.soulbeet.app.R
import org.soulbeet.app.data.AlbumEditionUi
import org.soulbeet.core.FfiOnlineAlbumMatch
import java.time.LocalDate
import java.time.YearMonth
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle
import java.util.Locale

/** The dot stays with the word before it, so no line begins with one. */
private const val DOT = "\u00A0· "

/** What the catalog knows about this one edition of an album, or null when it knows no more than the year. */
@Composable
internal fun editionFacts(album: FfiOnlineAlbumMatch): String? = listOfNotNull(
    album.releaseDate?.takeIf { it.length > 4 }?.let { releaseDate(it) },
    album.country?.let { countryName(it) },
    album.format,
    album.edition,
).filter { it.isNotBlank() }.joinToString(DOT).ifEmpty { null }

/** The line about [edition]. The date and the barcode are there where [all] has one that looks the same without them. */
@Composable
internal fun editionLine(edition: AlbumEditionUi, all: List<AlbumEditionUi>, songs: String): String {
    fun shown(edition: AlbumEditionUi) = edition.copy(id = "", date = null, barcode = null)
    val twins = all.filter { it.id != edition.id && shown(it) == shown(edition) }
    val date = edition.date?.takeIf { date -> twins.any { it.date != date } }
    val barcode = edition.barcode?.takeIf { twins.any { it.date == edition.date } }
    return listOfNotNull(
        date?.let { releaseDate(it) } ?: edition.year,
        edition.country?.let { countryName(it) },
        edition.format,
        songs,
        barcode?.let { stringResource(R.string.search_edition_barcode, it) },
    ).joinToString(DOT)
}

@Composable
private fun countryName(code: String): String = when (code) {
    "XW" -> stringResource(R.string.search_released_worldwide)
    "XE" -> stringResource(R.string.search_released_in_europe)
    else -> Locale("", code).getDisplayCountry(LocalConfiguration.current.locales[0])
}

/** [date] is known to the day, the month or the year. */
@Composable
private fun releaseDate(date: String): String {
    val locale = LocalConfiguration.current.locales[0]
    return runCatching {
        when (date.length) {
            10 -> LocalDate.parse(date).format(DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM).withLocale(locale))
            7 -> YearMonth.parse(date).format(DateTimeFormatter.ofPattern("LLL yyyy", locale))
            else -> date
        }
    }.getOrDefault(date)
}
