package org.soulbeet.app

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.KeyEvent
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.appcompat.app.AppCompatActivity
import androidx.browser.customtabs.CustomTabColorSchemeParams
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.IncomingIntentRouter
import org.soulbeet.app.data.IncomingRoute
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.tv.SoulbeetTv
import org.soulbeet.app.ui.SoulbeetApp
import org.soulbeet.app.ui.components.LocalAppStart
import org.soulbeet.app.ui.components.LocalUndoWindows
import org.soulbeet.app.ui.components.UndoWindows

internal val Context.isTelevision: Boolean
    get() = resources.configuration.uiMode and Configuration.UI_MODE_TYPE_MASK == Configuration.UI_MODE_TYPE_TELEVISION ||
        packageManager.hasSystemFeature(PackageManager.FEATURE_LEANBACK)

class MainActivity : AppCompatActivity() {

    private val viewModel: MainViewModel by viewModels()
    private val television by lazy { isTelevision }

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
            if (television) {
                SoulbeetTv(viewModel)
            } else {
                val off by remember { viewModel.uiState.map { it.decisionsOff }.distinctUntilChanged() }
                    .collectAsState(DecisionsOff())
                CompositionLocalProvider(
                    LocalSongDecisions provides viewModel.decisions,
                    LocalDecisionsOff provides off,
                    LocalAppStart provides viewModel.startId,
                    LocalUndoWindows provides remember { UndoWindows() },
                ) {
                    SoulbeetApp(
                        viewModel = viewModel,
                        onLaunchCustomTab = ::launchAuthCustomTab,
                        onPromptNotificationPermissionOnce = ::promptNotificationPermissionOnce,
                    )
                }
            }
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

    override fun onStop() {
        // Turning the phone is no way out.
        if (!isChangingConfigurations) viewModel.clips.putAway()
        super.onStop()
    }

    override fun onResume() {
        super.onResume()
        viewModel.onActivityResumed()
    }

    private fun handleIncomingIntent(incoming: Intent?) {
        val route = IncomingIntentRouter.parseIntent(incoming) ?: return
        if (television && route != IncomingRoute.OpenNowPlaying) return
        viewModel.handleIncomingRoute(route)
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (television && viewModel.uiState.value.playback.currentTrackId != null) {
            val action = when (event.keyCode) {
                KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE -> viewModel::togglePlayPause
                KeyEvent.KEYCODE_MEDIA_NEXT -> viewModel::skipNext
                KeyEvent.KEYCODE_MEDIA_PREVIOUS -> viewModel::skipPrevious
                else -> return super.dispatchKeyEvent(event)
            }
            if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) action()
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    /** Whether a browser took [url]. */
    private fun launchAuthCustomTab(url: String): Boolean {
        val uri = Uri.parse(url)
        val toolbarColors = CustomTabColorSchemeParams.Builder()
            .setToolbarColor(0xFF0F0518.toInt())
            .build()
        val customTabsIntent = CustomTabsIntent.Builder()
            .setDefaultColorSchemeParams(toolbarColors)
            .setShowTitle(true)
            .build()
        return runCatching { customTabsIntent.launchUrl(this, uri) }
            .recoverCatching {
                startActivity(Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE))
            }
            .isSuccess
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
