package org.soulbeet.app.tv

import android.app.Application
import android.content.pm.PackageManager
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.MainActivity
import org.soulbeet.app.isTelevision

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class TvLauncherTest {
    private val context = ApplicationProvider.getApplicationContext<Application>()
    private val manager = context.packageManager

    @Test
    fun bothLaunchersOpenTheSameActivity() {
        val name = context.packageName
        val phone = manager.getLaunchIntentForPackage(name)
        val tv = manager.getLeanbackLaunchIntentForPackage(name)
        assertEquals(MainActivity::class.java.name, phone?.component?.className)
        assertEquals(phone?.component, tv?.component)
        assertNotNull(manager.getApplicationBanner(name))
    }

    @Test
    @Config(qualifiers = "land")
    fun landscapeOnlySwitchesToTvWhenLeanbackIsAvailable() {
        assertFalse(context.isTelevision)
        shadowOf(manager).setSystemFeature(PackageManager.FEATURE_LEANBACK, true)
        assertTrue(context.isTelevision)
    }

    @Test
    @Config(qualifiers = "television")
    fun tvModeAlsoWorksWithoutLeanbackFeature() {
        shadowOf(manager).setSystemFeature(PackageManager.FEATURE_LEANBACK, false)
        assertTrue(context.isTelevision)
    }
}
