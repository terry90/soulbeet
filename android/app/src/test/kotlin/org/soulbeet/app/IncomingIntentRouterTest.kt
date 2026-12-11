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
}
