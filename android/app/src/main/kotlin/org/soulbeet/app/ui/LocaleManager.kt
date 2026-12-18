package org.soulbeet.app.ui

import android.content.Context
import androidx.appcompat.app.AppCompatDelegate
import androidx.core.os.LocaleListCompat
import androidx.glance.appwidget.updateAll
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.widget.SoulbeetGlanceWidget
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.SoulbeetMediaRepository

/**
 * Coordinates runtime locale changes across AppCompat Activities, OS notification channels,
 * Glance home-screen widgets, Media3 / Android Auto sessions, and the Rust `client-core` hook.
 */
object LocaleManager {

    /**
     * Applies [tag] (`null` / blank = Auto/System, otherwise `"en"`, `"fr"`, `"de"`, `"es"`, `"ru"`)
     * across every Android surface:
     * 1. AppCompat per-app locale (`AppCompatDelegate.setApplicationLocales`)
     * 2. Localized non-Activity `Context` via [LocalizedContext.wrap]
     * 3. Notification channel refresh (`ShareNotificationManager.ensureChannel`)
     * 4. Glance widget refresh (`SoulbeetGlanceWidget().updateAll`, safely guarded for tests)
     * 5. Invokes [onCoreLocaleUpdated] with the resolved BCP-47 code (`en`/`fr`/`de`/`es`/`ru`) BEFORE
     *    notifying Media3 / Android Auto (`SoulbeetMediaRepository.shared.notifyLocaleChanged()`),
     *    so Rust `auto_browse` and `endless` already hold the updated locale when Android Auto
     *    reloads its browse tree.
     */
    suspend fun applyAppLocale(
        context: Context,
        tag: String?,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
        onCoreLocaleUpdated: ((effectiveBcp47: String) -> Unit)? = null,
    ) {
        val cleanTag = tag?.trim()?.takeIf { it.isNotEmpty() }
        val appContext = context.applicationContext ?: context
        val locales = if (cleanTag == null) {
            LocaleListCompat.getEmptyLocaleList()
        } else {
            LocaleListCompat.forLanguageTags(cleanTag)
        }
        withContext(Dispatchers.Main.immediate) {
            runCatching {
                AppCompatDelegate.setApplicationLocales(locales)
            }
        }

        val localizedCtx = LocalizedContext.wrap(appContext, cleanTag)
        runCatching {
            ShareNotificationManager.ensureChannel(localizedCtx)
        }

        withContext(ioDispatcher) {
            runCatching {
                SoulbeetGlanceWidget().updateAll(localizedCtx)
            }
        }

        val effectiveBcp47 = LocalizedContext.effectiveBcp47(localizedCtx, cleanTag)
        onCoreLocaleUpdated?.invoke(effectiveBcp47)
        SoulbeetMediaRepository.shared.notifyLocaleChanged()
    }
}
