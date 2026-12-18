package org.soulbeet.app

import android.Manifest
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.appcompat.app.AppCompatActivity
import androidx.browser.customtabs.CustomTabColorSchemeParams
import androidx.browser.customtabs.CustomTabsIntent
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.IncomingIntentRouter
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.ui.SoulbeetApp

/**
 * Single-activity edge-to-edge Jetpack Compose host for Soulbeet Android Mobile.
 */
class MainActivity : AppCompatActivity() {

    private val viewModel: MainViewModel by viewModels()

    private val notificationPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { _ -> }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
        )
        if (AppPreferencesStore.readOledModeSync(this)) {
            window.decorView.setBackgroundColor(Color.BLACK)
        }
        if (savedInstanceState == null) {
            handleIncomingIntent(intent)
        }
        setContent {
            SoulbeetApp(
                viewModel = viewModel,
                onLaunchCustomTab = ::launchAuthCustomTab,
                onPromptNotificationPermissionOnce = ::promptNotificationPermissionOnce,
            )
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIncomingIntent(intent)
    }

    override fun onStart() {
        super.onStart()
        viewModel.onAppForegrounded()
    }

    override fun onResume() {
        super.onResume()
        viewModel.onActivityResumed()
    }

    private fun handleIncomingIntent(incoming: Intent?) {
        val route = IncomingIntentRouter.parseIntent(incoming) ?: return
        viewModel.handleIncomingRoute(route)
    }

    private fun launchAuthCustomTab(url: String) {
        val uri = Uri.parse(url)
        val toolbarColors = CustomTabColorSchemeParams.Builder()
            .setToolbarColor(0xFF0F0518.toInt())
            .build()
        val customTabsIntent = CustomTabsIntent.Builder()
            .setDefaultColorSchemeParams(toolbarColors)
            .setShowTitle(true)
            .build()
        try {
            customTabsIntent.launchUrl(this, uri)
        } catch (_: Exception) {
            val fallback = Intent(Intent.ACTION_VIEW, uri).apply {
                addCategory(Intent.CATEGORY_BROWSABLE)
            }
            runCatching { startActivity(fallback) }
        }
    }

    private fun promptNotificationPermissionOnce() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return
        if (ShareNotificationManager.hasPostNotificationsPermission(this)) return
        if (hasPromptedNotificationPermission(this)) return
        markNotificationPermissionPrompted(this)
        notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
    }

    companion object {
        private const val PERMISSION_PREFS_NAME = "soulbeet_permission_prefs"
        private const val KEY_POST_NOTIFICATIONS_PROMPTED = "post_notifications_prompted"

        internal fun hasPromptedNotificationPermission(context: Context): Boolean =
            context.applicationContext
                .getSharedPreferences(PERMISSION_PREFS_NAME, Context.MODE_PRIVATE)
                .getBoolean(KEY_POST_NOTIFICATIONS_PROMPTED, false)

        internal fun markNotificationPermissionPrompted(context: Context) {
            context.applicationContext
                .getSharedPreferences(PERMISSION_PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putBoolean(KEY_POST_NOTIFICATIONS_PROMPTED, true)
                .apply()
        }
    }
}
