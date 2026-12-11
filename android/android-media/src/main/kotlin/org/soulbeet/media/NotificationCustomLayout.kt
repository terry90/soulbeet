package org.soulbeet.media

import android.content.Context
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.CommandButton
import androidx.media3.session.DefaultMediaNotificationProvider
import androidx.media3.session.MediaSession
import com.google.common.collect.ImmutableList

/**
 * Builds the 2-slot context-aware custom layout for Android Lockscreen and Quick Settings media
 * notifications across API 26-36 without affecting Android Auto's [AutoCustomActions.buildCustomLayout].
 *
 * - **Pending Discovery track:** Slot 1 = `Keep`, Slot 2 = `Drop`.
 * - **Permanent Library track:** Slot 1 = `Star` / `Unstar`, Slot 2 = configured secondary action
 *   (`1★ & Skip` or `Track Radio`).
 *
 * On API 26-32, compact view indices are intentionally omitted on custom buttons so compact
 * notification view preserves `[Previous, Play/Pause, Next]` while expanded view and Android 13-15
 * SystemUI Media Controls display both context-aware custom actions cleanly.
 */
@OptIn(UnstableApi::class)
object NotificationCustomLayout {

    fun buildNotificationCustomLayout(
        trackContext: TrackActionContext?,
        secondaryLibraryAction: LibrarySecondaryAction = LibrarySecondaryAction.DISLIKE_SKIP,
    ): List<CommandButton> {
        if (trackContext == null) return emptyList()

        return if (trackContext.isPendingDiscovery) {
            listOf(
                CommandButton.Builder()
                    .setDisplayName("Keep")
                    .setIconResId(R.drawable.ic_soulbeet_keep)
                    .setSessionCommand(AutoCustomActions.COMMAND_KEEP_DISCOVERY)
                    .setEnabled(true)
                    .setExtras(Bundle.EMPTY)
                    .build(),
                CommandButton.Builder()
                    .setDisplayName("Drop")
                    .setIconResId(R.drawable.ic_soulbeet_drop)
                    .setSessionCommand(AutoCustomActions.COMMAND_DROP_DISCOVERY)
                    .setEnabled(true)
                    .setExtras(Bundle.EMPTY)
                    .build(),
            )
        } else {
            val starButton = CommandButton.Builder()
                .setDisplayName(if (trackContext.isStarred) "Unstar" else "Star")
                .setIconResId(
                    if (trackContext.isStarred) {
                        R.drawable.ic_soulbeet_star_filled
                    } else {
                        R.drawable.ic_soulbeet_star_outline
                    },
                )
                .setSessionCommand(AutoCustomActions.COMMAND_STAR_TOGGLE)
                .setEnabled(true)
                .setExtras(Bundle.EMPTY)
                .build()

            val secondaryButton = when (secondaryLibraryAction) {
                LibrarySecondaryAction.DISLIKE_SKIP -> CommandButton.Builder()
                    .setDisplayName("Dislike & Skip")
                    .setIconResId(R.drawable.ic_soulbeet_thumb_down)
                    .setSessionCommand(AutoCustomActions.COMMAND_DISLIKE_SKIP)
                    .setEnabled(true)
                    .setExtras(Bundle.EMPTY)
                    .build()

                LibrarySecondaryAction.START_RADIO -> CommandButton.Builder()
                    .setDisplayName("Track Radio")
                    .setIconResId(R.drawable.ic_soulbeet_radio)
                    .setSessionCommand(AutoCustomActions.COMMAND_START_RADIO)
                    .setEnabled(true)
                    .setExtras(Bundle.EMPTY)
                    .build()
            }

            listOf(starButton, secondaryButton)
        }
    }

    /**
     * Identifies Android Auto / Automotive head unit controllers so they continue receiving the
     * dedicated [AutoCustomActions.buildCustomLayout] without interference.
     */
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
 * and ensuring up to 2 context-aware custom actions (`Keep / Drop` or `Star / Secondary`) appear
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
        val baseButtons = super.getMediaButtons(
            session,
            playerCommands,
            customLayout,
            showPauseButton,
        )
        if (customLayout.isEmpty()) return baseButtons

        // Verify custom buttons from customLayout are preserved alongside standard transport buttons.
        val existingActions = baseButtons.mapNotNull { it.sessionCommand?.customAction }.toSet()
        val missingCustom = customLayout.filter { btn ->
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
