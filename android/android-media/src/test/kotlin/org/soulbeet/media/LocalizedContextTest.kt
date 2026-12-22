package org.soulbeet.media

import android.app.Application
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.util.Locale

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class LocalizedContextTest {

    @Test
    fun wrapReturnsOriginalContextWhenTagIsNullOrBlank() {
        val base = ApplicationProvider.getApplicationContext<Application>()
        assertSame(base, LocalizedContext.wrap(base, null))
        assertSame(base, LocalizedContext.wrap(base, ""))
        assertSame(base, LocalizedContext.wrap(base, "   "))
    }

    @Test
    fun wrapResolvesFrenchGermanSpanishAndEnglishResources() {
        val base = ApplicationProvider.getApplicationContext<Application>()

        val enCtx = LocalizedContext.wrap(base, "en")
        assertEquals("Keep", enCtx.getString(R.string.auto_action_keep))
        assertEquals("Continue listening", enCtx.getString(R.string.auto_continue_listening))

        val frCtx = LocalizedContext.wrap(base, "fr")
        assertEquals("Garder", frCtx.getString(R.string.auto_action_keep))
        assertEquals("Lecture continue", frCtx.getString(R.string.auto_continue_listening))

        val deCtx = LocalizedContext.wrap(base, "de")
        assertEquals("Behalten", deCtx.getString(R.string.auto_action_keep))
        assertEquals("Weiterhören", deCtx.getString(R.string.auto_continue_listening))

        val esCtx = LocalizedContext.wrap(base, "es")
        assertEquals("Guardar", esCtx.getString(R.string.auto_action_keep))
        assertEquals("Seguir escuchando", esCtx.getString(R.string.auto_continue_listening))

        val ruCtx = LocalizedContext.wrap(base, "ru")
        assertEquals("Оставить", ruCtx.getString(R.string.auto_action_keep))
        assertEquals("Продолжить", ruCtx.getString(R.string.auto_continue_listening))
    }

    @Test
    fun effectiveBcp47MapsRegionalVariantsAndFallsBackToEnglish() {
        val base = ApplicationProvider.getApplicationContext<Application>()

        assertEquals("fr", LocalizedContext.effectiveBcp47(base, "fr-CA"))
        assertEquals("de", LocalizedContext.effectiveBcp47(base, "de-AT"))
        assertEquals("es", LocalizedContext.effectiveBcp47(base, "es-419"))
        assertEquals("ru", LocalizedContext.effectiveBcp47(base, "ru-RU"))
        assertEquals("en", LocalizedContext.effectiveBcp47(base, "en-GB"))
        assertEquals("fr", LocalizedContext.effectiveBcp47(base, "FR_fr"))
        assertEquals("en", LocalizedContext.effectiveBcp47(base, "ja-JP"))
        assertEquals("en", LocalizedContext.effectiveBcp47(base, "unknown"))

        val previousDefault = Locale.getDefault()
        try {
            LocalizedContext.writeSavedLocaleTag(base, null)
            Locale.setDefault(Locale.CANADA_FRENCH)
            assertEquals("fr", LocalizedContext.effectiveBcp47(base, null))

            Locale.setDefault(Locale.JAPAN)
            assertEquals("en", LocalizedContext.effectiveBcp47(base, null))
        } finally {
            Locale.setDefault(previousDefault)
        }
    }

    @Test
    fun savedLocaleTagRoundTripsThroughUiSyncSharedPreferences() {
        val base = ApplicationProvider.getApplicationContext<Application>()
        LocalizedContext.writeSavedLocaleTag(base, null)
        assertNull(LocalizedContext.readSavedLocaleTag(base))

        LocalizedContext.writeSavedLocaleTag(base, "de")
        assertEquals("de", LocalizedContext.readSavedLocaleTag(base))
        assertEquals("de", LocalizedContext.effectiveBcp47(base))

        LocalizedContext.writeSavedLocaleTag(base, "  ")
        assertNull(LocalizedContext.readSavedLocaleTag(base))
    }

    @OptIn(UnstableApi::class)
    @Test
    fun mediaCustomActionsAndRecentRootUseLocalizedContextStrings() {
        val base = ApplicationProvider.getApplicationContext<Application>()
        val frCtx = LocalizedContext.wrap(base, "fr")

        val discoveryButtons = AutoCustomActions.buildCustomLayout(
            trackContext = TrackActionContext("d-1", isPendingDiscovery = true, isStarred = false),
            context = frCtx,
        )
        assertEquals(listOf("Garder", "Passer"), discoveryButtons.map { it.displayName.toString() })

        val libraryRadioButtons = AutoCustomActions.buildCustomLayout(
            trackContext = TrackActionContext("s-1", isPendingDiscovery = false, isStarred = false),
            secondaryLibraryAction = LibrarySecondaryAction.START_RADIO,
            context = frCtx,
        )
        assertEquals(listOf("Ajouter aux favoris", "Radio du titre"), libraryRadioButtons.map { it.displayName.toString() })

        val starredDislikeButtons = AutoCustomActions.buildCustomLayout(
            trackContext = TrackActionContext("s-2", isPendingDiscovery = false, isStarred = true),
            secondaryLibraryAction = LibrarySecondaryAction.DISLIKE_SKIP,
            context = frCtx,
        )
        assertEquals(listOf("Retirer des favoris", "1★ et passer"), starredDislikeButtons.map { it.displayName.toString() })

        val dropButtons = AutoCustomActions.buildCustomLayout(
            trackContext = TrackActionContext("d-2", isPendingDiscovery = true, isStarred = false),
            secondaryLibraryAction = LibrarySecondaryAction.DISLIKE_SKIP,
            context = frCtx,
        )
        assertEquals(listOf("Garder", "Ignorer"), dropButtons.map { it.displayName.toString() })

        val recentRoot = AutoBrowseTree.recentRootMediaItem(frCtx)
        assertEquals("Lecture continue", recentRoot.mediaMetadata.title?.toString())
    }
}
