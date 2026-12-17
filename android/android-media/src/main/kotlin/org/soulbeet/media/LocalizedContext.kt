package org.soulbeet.media

import android.content.Context
import android.content.res.Configuration
import android.os.LocaleList
import java.util.Locale

/**
 * Helper for resolving and applying the persisted per-app locale inside non-Activity Android
 * components (services, notification builders, Glance widgets, and WorkManager workers), which
 * do not automatically receive AppCompat's per-Activity locale configuration on API < 33 or
 * inside remote widget / service contexts.
 */
object LocalizedContext {

    const val UI_SYNC_PREFS_NAME: String = "soulbeet_ui_sync"
    const val UI_SYNC_KEY_LOCALE: String = "ui_locale"
    const val DEFAULT_LOCALE: String = "en"
    val SUPPORTED_LOCALES: Set<String> = setOf("en", "fr", "de", "es", "ru")

    /**
     * Wraps [context] with a configuration override for [localeTag].
     *
     * When [localeTag] is null or blank (Auto / System), returns [context] unchanged so the host
     * configuration's locale remains active.
     */
    fun wrap(context: Context, localeTag: String?): Context {
        val cleanTag = localeTag?.trim()?.takeIf { it.isNotEmpty() } ?: return context
        val locale = Locale.forLanguageTag(cleanTag)
        if (locale.language.isNullOrBlank()) return context
        val config = Configuration(context.resources.configuration)
        config.setLocales(LocaleList(locale))
        return context.createConfigurationContext(config)
    }

    /**
     * Convenience wrapper applying the locale tag currently mirrored in `soulbeet_ui_sync`.
     */
    fun wrapSaved(context: Context): Context = wrap(context, readSavedLocaleTag(context))

    /**
     * Synchronously reads the user's explicit locale tag (`"ui_locale"`) from `soulbeet_ui_sync`
     * `SharedPreferences`, returning `null` when Auto / System is selected.
     */
    fun readSavedLocaleTag(context: Context): String? =
        runCatching {
            (context.applicationContext ?: context)
                .getSharedPreferences(UI_SYNC_PREFS_NAME, Context.MODE_PRIVATE)
                .getString(UI_SYNC_KEY_LOCALE, null)
                ?.trim()
                ?.takeIf { it.isNotEmpty() }
        }.getOrNull()

    /**
     * Synchronously mirrors the explicit locale tag (or removes it for Auto / System) in
     * `soulbeet_ui_sync` `SharedPreferences`.
     */
    fun writeSavedLocaleTag(context: Context, localeTag: String?) {
        val cleanTag = localeTag?.trim()?.takeIf { it.isNotEmpty() }
        runCatching {
            val prefs = (context.applicationContext ?: context)
                .getSharedPreferences(UI_SYNC_PREFS_NAME, Context.MODE_PRIVATE)
            val current = prefs.getString(UI_SYNC_KEY_LOCALE, null)?.trim()?.takeIf { it.isNotEmpty() }
            if (current != cleanTag) {
                prefs.edit().apply {
                    if (cleanTag == null) {
                        remove(UI_SYNC_KEY_LOCALE)
                    } else {
                        putString(UI_SYNC_KEY_LOCALE, cleanTag)
                    }
                }.apply()
            }
        }
    }

    /**
     * Resolves the effective supported BCP-47 locale (`en`, `fr`, `de`, `es`, or `ru`, defaulting to
     * `en`) from [savedTag] (defaulting to [readSavedLocaleTag]) or `Locale.getDefault()`.
     */
    fun effectiveBcp47(
        context: Context,
        savedTag: String? = readSavedLocaleTag(context),
    ): String {
        val candidate = savedTag?.trim()?.takeIf { it.isNotEmpty() }
            ?: Locale.getDefault().toLanguageTag()
        return normalizeToSupportedBcp47(candidate)
    }

    internal fun normalizeToSupportedBcp47(rawTag: String?): String {
        val clean = rawTag?.trim()?.replace('_', '-')?.takeIf { it.isNotEmpty() }
            ?: return DEFAULT_LOCALE
        val primary = clean.substringBefore('-').lowercase(Locale.ROOT)
        return if (primary in SUPPORTED_LOCALES) primary else DEFAULT_LOCALE
    }
}
