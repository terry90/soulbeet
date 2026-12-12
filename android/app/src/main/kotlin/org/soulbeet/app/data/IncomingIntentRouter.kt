package org.soulbeet.app.data

import android.content.Intent
import android.net.Uri

sealed interface IncomingRoute {
    data class SharedText(val rawText: String) : IncomingRoute
    data class DevicePairingUri(val rawUri: String) : IncomingRoute
    data class OidcCallback(
        val code: String?,
        val error: String?,
        val state: String?,
    ) : IncomingRoute
    data object OpenNowPlaying : IncomingRoute
    data class OpenSharedBatch(
        val batchId: String,
        val notificationId: String?,
    ) : IncomingRoute
    data object OpenNotificationsInbox : IncomingRoute
}

/**
 * Pure parser routing Android `ACTION_SEND` (`text/plain`) and `ACTION_VIEW` (`soulbeet://...`)
 * intents for both cold-start (`onCreate`) and warm (`onNewIntent`) launches.
 */
object IncomingIntentRouter {

    const val SCHEME_SOULBEET: String = "soulbeet"
    const val HOST_PAIR: String = "pair"
    const val HOST_AUTH: String = "auth"
    const val HOST_NOW_PLAYING: String = "now-playing"
    const val HOST_SHARE: String = "share"
    const val HOST_NOTIFICATIONS: String = "notifications"
    const val PATH_AUTH_CALLBACK: String = "/callback"
    const val ANDROID_OIDC_REDIRECT_URI: String = "soulbeet://auth/callback"

    private val SAFE_ID_REGEX: Regex = Regex("^[A-Za-z0-9_-]{1,128}$")

    fun parseIntent(intent: Intent?): IncomingRoute? {
        if (intent == null) return null
        if ((intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return null
        return when (intent.action) {
            Intent.ACTION_SEND -> parseShareIntent(intent)
            Intent.ACTION_VIEW -> parseUri(intent.data)
            else -> null
        }
    }

    private fun parseShareIntent(intent: Intent): IncomingRoute.SharedText? {
        val text = intent.getStringExtra(Intent.EXTRA_TEXT)?.trim().orEmpty()
        val subject = intent.getStringExtra(Intent.EXTRA_SUBJECT)?.trim().orEmpty()
        val combined = when {
            text.isNotEmpty() && subject.isNotEmpty() && !text.contains(subject, ignoreCase = true) ->
                "$subject $text"
            text.isNotEmpty() -> text
            subject.isNotEmpty() -> subject
            else -> ""
        }
        return combined.takeIf { it.isNotBlank() }?.let { IncomingRoute.SharedText(it) }
    }

    fun parseUri(uri: Uri?): IncomingRoute? {
        if (uri == null || uri.isOpaque) return null
        if (!uri.scheme.equals(SCHEME_SOULBEET, ignoreCase = true)) return null
        val host = uri.host?.lowercase() ?: return null
        return when (host) {
            HOST_PAIR -> IncomingRoute.DevicePairingUri(uri.toString())
            HOST_NOW_PLAYING -> IncomingRoute.OpenNowPlaying
            HOST_NOTIFICATIONS -> {
                if (uri.pathSegments.isEmpty()) IncomingRoute.OpenNotificationsInbox else null
            }
            HOST_SHARE -> {
                val segments = uri.pathSegments
                if (segments.size != 1) return null
                val batchId = segments[0].trim()
                if (!SAFE_ID_REGEX.matches(batchId)) return null
                val notifId = uri.getQueryParameter("notif")
                    ?.trim()
                    ?.takeIf { it.isNotEmpty() && SAFE_ID_REGEX.matches(it) }
                IncomingRoute.OpenSharedBatch(batchId = batchId, notificationId = notifId)
            }
            HOST_AUTH -> {
                val path = uri.path.orEmpty().trimEnd('/')
                if (path == PATH_AUTH_CALLBACK) {
                    IncomingRoute.OidcCallback(
                        code = uri.getQueryParameter("code")?.trim()?.takeIf { it.isNotEmpty() },
                        error = uri.getQueryParameter("error")?.trim()?.takeIf { it.isNotEmpty() },
                        state = uri.getQueryParameter("state")?.trim()?.takeIf { it.isNotEmpty() },
                    )
                } else {
                    null
                }
            }
            else -> null
        }
    }
}
