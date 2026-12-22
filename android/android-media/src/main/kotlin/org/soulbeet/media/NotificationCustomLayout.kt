package org.soulbeet.media

import android.content.Context
import androidx.annotation.OptIn
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.CommandButton
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.MediaSession
import com.google.common.collect.ImmutableList

/**
 * The framework layout is shared with older Android Auto hosts. Drop and a one-star rating have no
 * Undo here, and only the listener who chose them in Settings sees them.
 */
@OptIn(UnstableApi::class)
object NotificationCustomLayout {

    fun buildNotificationCustomLayout(
        trackContext: TrackActionContext?,
        secondaryLibraryAction: LibrarySecondaryAction = LibrarySecondaryAction.START_RADIO,
    ): List<CommandButton> = AutoCustomActions.buildCustomLayout(trackContext, secondaryLibraryAction)

    /** Expanded phone notifications already provide Next whenever the player can advance. */
    internal fun notificationButtons(
        buttons: ImmutableList<CommandButton>,
        commands: Player.Commands,
    ): ImmutableList<CommandButton> {
        if (!commands.contains(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM) &&
            !commands.contains(Player.COMMAND_SEEK_TO_NEXT)
        ) return buttons
        return ImmutableList.copyOf(buttons.filterNot { it.icon == CommandButton.ICON_NEXT })
    }

    /** Identifies Android Auto and Automotive controllers. */
    fun isAndroidAutoController(
        session: MediaSession,
        controller: MediaSession.ControllerInfo,
    ): Boolean {
        if (session.isAutoCompanionController(controller) ||
            session.isAutomotiveController(controller)
        ) {
            return true
        }
        return isAutomotivePackageName(controller.packageName)
    }

    internal fun isAutomotivePackageName(packageName: String): Boolean =
        packageName == "com.google.android.projection.gearhead" ||
            packageName.startsWith("com.google.android.apps.automotive") ||
            packageName.startsWith("com.android.car.")
}

/**
 * Custom [DefaultMediaNotificationProvider] configuring Soulbeet's monochrome notification icon
 * and ensuring up to 2 context-aware custom actions (Keep and Skip or Drop, or the heart and what Settings say) appear
 * cleanly alongside standard transport controls in Lockscreen and Quick Settings media cards.
 */
@OptIn(UnstableApi::class)
class SoulbeetMediaNotificationProvider(
    context: Context,
) : DefaultMediaNotificationProvider(context) {

    init {
        setSmallIcon(R.drawable.ic_auto_notification)
    }

    override fun getMediaButtons(
        session: MediaSession,
        playerCommands: Player.Commands,
        customLayout: ImmutableList<CommandButton>,
        showPauseButton: Boolean,
    ): ImmutableList<CommandButton> {
        val notificationLayout = NotificationCustomLayout.notificationButtons(customLayout, playerCommands)
        val baseButtons = super.getMediaButtons(
            session,
            playerCommands,
            notificationLayout,
            showPauseButton,
        )
        if (notificationLayout.isEmpty()) return baseButtons

        // Verify custom buttons from customLayout are preserved alongside standard transport buttons.
        val existingActions = baseButtons.mapNotNull { it.sessionCommand?.customAction }.toSet()
        val missingCustom = notificationLayout.filter { btn ->
            val action = btn.sessionCommand?.customAction
            action != null && action !in existingActions && btn.isEnabled
        }
        if (missingCustom.isEmpty()) return baseButtons

        return ImmutableList.builder<CommandButton>()
            .addAll(baseButtons)
            .addAll(missingCustom.take(2))
            .build()
    }
}
