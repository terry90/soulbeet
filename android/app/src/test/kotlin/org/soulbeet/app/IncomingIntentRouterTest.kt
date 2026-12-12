package org.soulbeet.app

import android.content.Intent
import android.net.Uri
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.IncomingIntentRouter
import org.soulbeet.app.data.IncomingRoute

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class IncomingIntentRouterTest {

    @Test
    fun parsesActionSendSharedTextAndSubject() {
        val intent = Intent(Intent.ACTION_SEND).apply {
            type = "text/plain"
            putExtra(Intent.EXTRA_SUBJECT, "Daft Punk - Digital Love")
            putExtra(Intent.EXTRA_TEXT, "https://open.spotify.com/track/2VEZx7NWsZ1D0eJ4uv5Fym")
        }
        val route = IncomingIntentRouter.parseIntent(intent)
        assertTrue(route is IncomingRoute.SharedText)
        assertEquals(
            "Daft Punk - Digital Love https://open.spotify.com/track/2VEZx7NWsZ1D0eJ4uv5Fym",
            (route as IncomingRoute.SharedText).rawText,
        )
    }

    @Test
    fun parsesSoulbeetDeepLinksAndRejectsUnknownSchemes() {
        val pairIntent = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=abc"),
        )
        assertTrue(IncomingIntentRouter.parseIntent(pairIntent) is IncomingRoute.DevicePairingUri)

        val callbackIntent = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("soulbeet://auth/callback?code=xyz&state=st1"),
        )
        val callback = IncomingIntentRouter.parseIntent(callbackIntent) as IncomingRoute.OidcCallback
        assertEquals("xyz", callback.code)
        assertEquals("st1", callback.state)
        assertNull(callback.error)

        val nowPlayingIntent = Intent(Intent.ACTION_VIEW, Uri.parse("soulbeet://now-playing"))
        assertEquals(IncomingRoute.OpenNowPlaying, IncomingIntentRouter.parseIntent(nowPlayingIntent))

        val foreignIntent = Intent(Intent.ACTION_VIEW, Uri.parse("https://example.com/pair"))
        assertNull(IncomingIntentRouter.parseIntent(foreignIntent))
    }

    @Test
    fun parsesShareBatchDeepLinksWithAndWithoutNotifAndTrailingSlash() {
        val withNotif = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("soulbeet://share/550e8400-e29b-41d4-a716-446655440000?notif=notif_42-abc"),
        )
        assertEquals(
            IncomingRoute.OpenSharedBatch(
                batchId = "550e8400-e29b-41d4-a716-446655440000",
                notificationId = "notif_42-abc",
            ),
            IncomingIntentRouter.parseIntent(withNotif),
        )

        val withoutNotif = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("soulbeet://share/batch_123"),
        )
        assertEquals(
            IncomingRoute.OpenSharedBatch(batchId = "batch_123", notificationId = null),
            IncomingIntentRouter.parseIntent(withoutNotif),
        )

        val trailingSlash = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("soulbeet://share/batch_456/?notif=n-789"),
        )
        assertEquals(
            IncomingRoute.OpenSharedBatch(batchId = "batch_456", notificationId = "n-789"),
            IncomingIntentRouter.parseIntent(trailingSlash),
        )

        val malformedNotif = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("soulbeet://share/batch_789?notif=..%2Fbad"),
        )
        assertEquals(
            IncomingRoute.OpenSharedBatch(batchId = "batch_789", notificationId = null),
            IncomingIntentRouter.parseIntent(malformedNotif),
        )
    }

    @Test
    fun parsesNotificationsInboxDeepLink() {
        val inbox = Intent(Intent.ACTION_VIEW, Uri.parse("soulbeet://notifications"))
        assertEquals(IncomingRoute.OpenNotificationsInbox, IncomingIntentRouter.parseIntent(inbox))

        val inboxSlash = Intent(Intent.ACTION_VIEW, Uri.parse("soulbeet://notifications/"))
        assertEquals(IncomingRoute.OpenNotificationsInbox, IncomingIntentRouter.parseIntent(inboxSlash))

        val unexpectedSubpath = Intent(Intent.ACTION_VIEW, Uri.parse("soulbeet://notifications/extra"))
        assertNull(IncomingIntentRouter.parseIntent(unexpectedSubpath))
    }

    @Test
    fun rejectsOpaqueUrisPathTraversalAndInvalidBatchIds() {
        assertNull(IncomingIntentRouter.parseUri(Uri.parse("soulbeet:share/batch-123")))
        assertNull(IncomingIntentRouter.parseUri(Uri.parse("soulbeet:notifications")))
        assertNull(IncomingIntentRouter.parseUri(Uri.parse("soulbeet://share/..%2Fsecret")))
        assertNull(IncomingIntentRouter.parseUri(Uri.parse("soulbeet://share/..")))
        assertNull(IncomingIntentRouter.parseUri(Uri.parse("soulbeet://share/batch/extra")))
        assertNull(IncomingIntentRouter.parseUri(Uri.parse("soulbeet://share/")))
        assertNull(IncomingIntentRouter.parseUri(Uri.parse("soulbeet://share")))
        assertNull(IncomingIntentRouter.parseUri(Uri.parse("soulbeet://share/bad.id")))
        assertNull(IncomingIntentRouter.parseUri(Uri.parse("soulbeet://share/${"a".repeat(129)}")))
    }

    @Test
    fun ignoresIntentsLaunchedFromHistory() {
        val shareFromHistory = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("soulbeet://share/batch_123?notif=n1"),
        ).apply {
            addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY)
        }
        assertNull(IncomingIntentRouter.parseIntent(shareFromHistory))

        val inboxFromHistory = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("soulbeet://notifications"),
        ).apply {
            addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY)
        }
        assertNull(IncomingIntentRouter.parseIntent(inboxFromHistory))

        val sendFromHistory = Intent(Intent.ACTION_SEND).apply {
            type = "text/plain"
            putExtra(Intent.EXTRA_TEXT, "https://open.spotify.com/track/abc")
            addFlags(Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY)
        }
        assertNull(IncomingIntentRouter.parseIntent(sendFromHistory))
    }
}
