package org.soulbeet.media

import androidx.annotation.OptIn
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import com.google.common.collect.ImmutableList
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NotificationCustomLayoutTest {

    @Test
    fun emptyWhenNoTrackContext() {
        val layout = NotificationCustomLayout.buildNotificationCustomLayout(null)
        assertTrue(layout.isEmpty())
    }

    @Test
    fun sharedFrameworkLayoutUsesReversibleDiscoveryActions() {
        val layout = NotificationCustomLayout.buildNotificationCustomLayout(
            TrackActionContext(
                trackId = "disc-1",
                isPendingDiscovery = true,
                isStarred = false,
            ),
        )
        assertEquals(2, layout.size)
        assertEquals(AutoCustomActions.ACTION_KEEP_DISCOVERY, layout[0].sessionCommand?.customAction)
        assertEquals("Keep", layout[0].displayName)
        assertEquals(R.drawable.ic_soulbeet_keep, layout[0].iconResId)

        assertEquals(AutoCustomActions.ACTION_SKIP_DISCOVERY, layout[1].sessionCommand?.customAction)
        assertEquals("Skip", layout[1].displayName)
        assertTrue(layout[1].iconResId != 0)

        val commands = Player.Commands.Builder().add(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM).build()
        val phone = NotificationCustomLayout.notificationButtons(ImmutableList.copyOf(layout), commands)
        assertEquals(listOf("Keep"), phone.map { it.displayName })
    }

    @Test
    fun nextOfThePhoneTakesThePlaceOfSkipButNeverOfDrop() {
        val layout = NotificationCustomLayout.buildNotificationCustomLayout(
            TrackActionContext("disc-1", isPendingDiscovery = true, isStarred = false),
            LibrarySecondaryAction.DISLIKE_SKIP,
        )
        val commands = Player.Commands.Builder().add(Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM).build()
        val phone = NotificationCustomLayout.notificationButtons(ImmutableList.copyOf(layout), commands)
        assertEquals(listOf("Keep", "Drop"), phone.map { it.displayName })
    }

    @Test
    fun libraryTrackBuildsStarAndSecondaryNotificationButtons() {
        val unstarred = NotificationCustomLayout.buildNotificationCustomLayout(
            trackContext = TrackActionContext(
                trackId = "lib-1",
                isPendingDiscovery = false,
                isStarred = false,
            ),
            secondaryLibraryAction = LibrarySecondaryAction.DISLIKE_SKIP,
        )
        assertEquals(2, unstarred.size)
        assertEquals(AutoCustomActions.ACTION_STAR_TOGGLE, unstarred[0].sessionCommand?.customAction)
        assertEquals("Add to favorites", unstarred[0].displayName)
        assertEquals(R.drawable.ic_soulbeet_heart_outline, unstarred[0].iconResId)
        assertEquals(AutoCustomActions.ACTION_DISLIKE_SKIP, unstarred[1].sessionCommand?.customAction)

        val starredRadio = NotificationCustomLayout.buildNotificationCustomLayout(
            trackContext = TrackActionContext(
                trackId = "lib-1",
                isPendingDiscovery = false,
                isStarred = true,
            ),
            secondaryLibraryAction = LibrarySecondaryAction.START_RADIO,
        )
        assertEquals(2, starredRadio.size)
        assertEquals("Remove from favorites", starredRadio[0].displayName)
        assertEquals(R.drawable.ic_soulbeet_heart_filled, starredRadio[0].iconResId)
        assertEquals(AutoCustomActions.ACTION_START_RADIO, starredRadio[1].sessionCommand?.customAction)
        assertEquals(R.drawable.ic_soulbeet_radio, starredRadio[1].iconResId)
    }

    @Test
    fun recognizesAndroidAutoAndAaosPackageNames() {
        assertTrue(NotificationCustomLayout.isAutomotivePackageName("com.google.android.projection.gearhead"))
        assertTrue(NotificationCustomLayout.isAutomotivePackageName("com.google.android.apps.automotive.media"))
        assertTrue(NotificationCustomLayout.isAutomotivePackageName("com.android.car.media"))
        assertFalse(NotificationCustomLayout.isAutomotivePackageName("com.android.systemui"))
        assertFalse(NotificationCustomLayout.isAutomotivePackageName("org.soulbeet.app"))
    }
}
