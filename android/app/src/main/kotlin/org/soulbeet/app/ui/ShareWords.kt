package org.soulbeet.app.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withStyle
import org.soulbeet.app.R
import org.soulbeet.app.data.parseNotificationEpochSec
import org.soulbeet.core.FfiUserNotification
import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.time.format.FormatStyle

/** What a message about shared music says, the same in the list and on the card. */
internal data class ShareWords(
    val sender: String,
    /** With the name of the sender, wherever that stands in it. */
    val sentence: String,
    val title: String,
    val artist: String,
) {
    /** Everything but the sentence, on one line. */
    val music: String get() = listOf(title, artist).filter { it.isNotEmpty() }.joinToString(" · ")

    /** The sentence with the sender in [style]. */
    fun sentence(style: SpanStyle): AnnotatedString = buildAnnotatedString {
        val at = if (sender.isEmpty()) -1 else sentence.indexOf(sender)
        if (at < 0) {
            append(sentence)
        } else {
            append(sentence.substring(0, at))
            withStyle(style) { append(sender) }
            append(sentence.substring(at + sender.length))
        }
    }
}

@Composable
internal fun shareWords(message: FfiUserNotification): ShareWords {
    val share = message.sharePayload ?: return ShareWords("", message.title, message.body, "")
    val sender = share.senderUsername.trim().ifEmpty { stringResource(R.string.notifications_someone) }
    val lead = share.leadTitle.trim().ifEmpty { stringResource(R.string.notifications_untitled_track) }
    val songs = share.trackCount.toInt()
    val (sentence, title) = when {
        share.isAlbum -> stringResource(R.string.notifications_share_album_title, sender) to
            share.leadAlbum.trim().ifEmpty { stringResource(R.string.notifications_album_fallback) }
        songs <= 1 -> stringResource(R.string.notifications_share_track_title, sender) to lead
        // The number is the first argument of these, the words the second.
        else -> pluralStringResource(R.plurals.notifications_share_tracks_title, songs, songs, sender) to
            pluralStringResource(R.plurals.notifications_share_multi_body, songs - 1, songs - 1, lead)
    }
    val artist = share.leadArtist.trim().ifEmpty { stringResource(R.string.notifications_unknown_artist) }
    return ShareWords(sender, sentence, title, artist)
}

/** How long ago, and from a week on the day. */
@Composable
internal fun shareAge(createdAt: String, nowMs: Long = System.currentTimeMillis()): String {
    val then = parseNotificationEpochSec(createdAt) ?: return ""
    val minutes = ((nowMs / 1_000 - then) / 60).coerceAtLeast(0).toInt()
    val hours = minutes / 60
    val days = hours / 24
    return when {
        minutes == 0 -> stringResource(R.string.android_age_now)
        hours == 0 -> pluralStringResource(R.plurals.android_age_minutes, minutes, minutes)
        days == 0 -> pluralStringResource(R.plurals.android_age_hours, hours, hours)
        days == 1 -> stringResource(R.string.android_age_yesterday)
        days < 7 -> pluralStringResource(R.plurals.android_age_days, days, days)
        else -> DateTimeFormatter.ofLocalizedDate(FormatStyle.MEDIUM)
            .withLocale(LocalConfiguration.current.locales[0])
            .format(Instant.ofEpochSecond(then).atZone(ZoneOffset.UTC))
    }
}
