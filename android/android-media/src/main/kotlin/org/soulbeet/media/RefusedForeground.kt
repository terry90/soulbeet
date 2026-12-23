package org.soulbeet.media

import android.app.ForegroundServiceStartNotAllowedException
import android.app.NotificationManager
import android.content.Context
import android.os.Build
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.CommandButton
import androidx.media3.session.MediaNotification
import androidx.media3.session.MediaSession
import com.google.common.collect.ImmutableList

/** From Android 12 on an app that is not visible may not bring its service to the foreground. */
internal inline fun ifForegroundIsRefused(start: () -> Unit, instead: () -> Unit) = try {
    start()
} catch (refused: IllegalStateException) {
    val isRefused = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && refused is ForegroundServiceStartNotAllowedException
    if (!isRefused) throw refused
    instead()
}

/** With a cover that comes late Media3 asks for the foreground once more, and nothing catches the refusal there. */
@OptIn(UnstableApi::class)
internal class LateCoverNotifications(
    private val context: Context,
    private val notifications: MediaNotification.Provider,
) : MediaNotification.Provider by notifications {
    override fun createNotification(
        session: MediaSession,
        customLayout: ImmutableList<CommandButton>,
        actionFactory: MediaNotification.ActionFactory,
        onNotificationChangedCallback: MediaNotification.Provider.Callback,
    ): MediaNotification = notifications.createNotification(session, customLayout, actionFactory) { withCover ->
        ifForegroundIsRefused({ onNotificationChangedCallback.onNotificationChanged(withCover) }) {
            context.getSystemService(NotificationManager::class.java)
                .notify(withCover.notificationId, withCover.notification)
        }
    }
}
