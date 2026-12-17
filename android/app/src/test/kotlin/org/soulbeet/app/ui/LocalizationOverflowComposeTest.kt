package org.soulbeet.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppTab
import org.soulbeet.app.R
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.DiscoveryCurationRow
import org.soulbeet.app.ui.screens.EndlessFeelSelector
import org.soulbeet.app.ui.screens.NowPlayingUtilityStrip
import org.soulbeet.app.ui.screens.SegmentedOptionChip
import org.soulbeet.media.ENDLESS_FEEL_BALANCED
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.ReplayGainMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h640dp-xxhdpi")
class LocalizationOverflowComposeTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val fontScales = listOf(1.0f, 1.3f)

    @Composable
    private fun LocalizedViewport(
        localeTag: String,
        fontScale: Float,
        content: @Composable () -> Unit,
    ) {
        val baseContext = LocalContext.current
        val localizedContext = LocalizedContext.wrap(baseContext, localeTag)
        val baseDensity = LocalDensity.current
        CompositionLocalProvider(
            LocalContext provides localizedContext,
            LocalConfiguration provides localizedContext.resources.configuration,
            LocalDensity provides Density(baseDensity.density, fontScale),
        ) {
            SoulbeetTheme {
                Box(
                    modifier = Modifier
                        .width(360.dp)
                        .testTag("viewport_root"),
                ) {
                    content()
                }
            }
        }
    }

    private fun assertTextFitsWithoutOverflow(
        text: String,
        localeTag: String,
        fontScale: Float,
    ) {
        val rootBounds = composeRule.onNodeWithTag("viewport_root").fetchSemanticsNode().boundsInRoot
        val nodeInteraction: SemanticsNodeInteraction = composeRule.onNodeWithText(text, useUnmergedTree = true)
        nodeInteraction.assertIsDisplayed()
        val semanticsNode = nodeInteraction.fetchSemanticsNode()
        val bounds = semanticsNode.boundsInRoot

        assertTrue(
            "[$localeTag @ ${fontScale}x] '$text' left edge (${bounds.left}) overflows viewport left (${rootBounds.left})",
            bounds.left >= rootBounds.left - 1f,
        )
        assertTrue(
            "[$localeTag @ ${fontScale}x] '$text' right edge (${bounds.right}) overflows viewport right (${rootBounds.right})",
            bounds.right <= rootBounds.right + 1f,
        )
        assertTrue(
            "[$localeTag @ ${fontScale}x] '$text' has non-positive dimensions (${bounds.width}x${bounds.height})",
            bounds.width > 0f && bounds.height > 0f,
        )

        val layoutResults = mutableListOf<TextLayoutResult>()
        semanticsNode.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(layoutResults)
        if (layoutResults.isNotEmpty()) {
            val layout = layoutResults.first()
            val lastLine = (layout.lineCount - 1).coerceAtLeast(0)
            val ellipsized = layout.lineCount > 0 && layout.isLineEllipsized(lastLine)
            val maxLineWidth = (0 until layout.lineCount).maxOfOrNull {
                layout.getLineRight(it) - layout.getLineLeft(it)
            } ?: 0f
            val clippedHorizontally = maxLineWidth > layout.size.width + 1f
            assertFalse(
                "[$localeTag @ ${fontScale}x] '$text' clipped/ellipsized at 360dp " +
                    "(ellipsized=$ellipsized, clippedHorizontally=$clippedHorizontally, " +
                    "didOverflowHeight=${layout.didOverflowHeight}, size=${layout.size}, " +
                    "maxLineWidth=$maxLineWidth, bounds=$bounds)",
                ellipsized || clippedHorizontally || layout.didOverflowHeight,
            )
        }
    }

    @Test
    fun discoveryCurationRowFitsWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                Box(modifier = Modifier.padding(horizontal = 20.dp)) {
                    DiscoveryCurationRow(
                        onDrop = {},
                        onStarAndKeep = {},
                        onKeep = {},
                    )
                }
            }
        }

        val expectedByLocale = mapOf(
            "en" to listOf("Drop", "Keep"),
            "fr" to listOf("Ignorer", "Garder"),
            "de" to listOf("Verwerfen", "Behalten"),
            "es" to listOf("Descartar", "Guardar"),
            "ru" to listOf("Убрать", "Оставить"),
        )

        for ((locale, labels) in expectedByLocale) {
            for (scale in fontScales) {
                activeLocale = locale
                activeScale = scale
                composeRule.waitForIdle()
                labels.forEach { label ->
                    assertTextFitsWithoutOverflow(label, locale, scale)
                }
            }
        }
    }

    @Test
    fun nowPlayingUtilityStripAndEndlessFeelFitWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    NowPlayingUtilityStrip(
                        deviceLabel = null,
                        isRemote = false,
                        isConnectConnected = true,
                        showLyricsPanel = false,
                        queueCount = 12,
                        showQueueCount = true,
                        onOpenConnect = {},
                        onToggleLyrics = {},
                        onOpenQueue = {},
                    )
                    EndlessFeelSelector(
                        feel = ENDLESS_FEEL_BALANCED,
                        onSelectFeel = {},
                    )
                }
            }
        }

        val expectedByLocale = mapOf(
            "en" to listOf("Devices", "Lyrics", "Queue", "Tight", "Balanced", "Adventurous"),
            "fr" to listOf("Appareils", "Paroles", "File", "Proche", "Équilibré", "Audacieux"),
            "de" to listOf("Geräte", "Songtexte", "Liste", "Eng", "Ausgewogen", "Entdecker"),
            "es" to listOf("Dispositivos", "Letras", "Cola", "Cercano", "Equilibrado", "Aventurero"),
            "ru" to listOf("Устройства", "Текст", "Очередь", "Точнее", "Баланс", "Смелее"),
        )

        for ((locale, labels) in expectedByLocale) {
            for (scale in fontScales) {
                activeLocale = locale
                activeScale = scale
                composeRule.waitForIdle()
                labels.forEach { label ->
                    assertTextFitsWithoutOverflow(label, locale, scale)
                }
            }
        }
    }

    @Test
    fun bottomNavigationBarFitsWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                SoulbeetBottomNavigationBar(
                    selectedTab = AppTab.HOME,
                    onSelectTab = {},
                )
            }
        }

        val expectedByLocale = mapOf(
            "en" to listOf("Home", "Discover", "Search", "Library"),
            "fr" to listOf("Accueil", "Découvrir", "Recherche", "Bibliothèque"),
            "de" to listOf("Start", "Entdecken", "Suche", "Mediathek"),
            "es" to listOf("Inicio", "Descubrir", "Buscar", "Biblioteca"),
            "ru" to listOf("Главная", "Обзор", "Поиск", "Медиатека"),
        )

        for ((locale, labels) in expectedByLocale) {
            for (scale in fontScales) {
                activeLocale = locale
                activeScale = scale
                composeRule.waitForIdle()
                labels.forEach { label ->
                    assertTextFitsWithoutOverflow(label, locale, scale)
                }
            }
        }
    }

    @OptIn(ExperimentalLayoutApi::class)
    @Test
    fun settingsLanguageAndReplayGainChipsFitWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    val autoLabel = stringResource(R.string.settings_language_auto)
                    val languageOptions = listOf(
                        null to autoLabel,
                        "en" to "English",
                        "fr" to "Français",
                        "de" to "Deutsch",
                        "es" to "Español",
                        "ru" to "Русский",
                    )
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        languageOptions.forEach { (tag, label) ->
                            SegmentedOptionChip(
                                label = label,
                                selected = tag == null,
                                onClick = {},
                                horizontalPadding = 12.dp,
                                modifier = Modifier.widthIn(min = 72.dp),
                            )
                        }
                    }

                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        ReplayGainMode.entries.forEach { modeOption ->
                            SegmentedOptionChip(
                                label = modeOption.label,
                                selected = modeOption == ReplayGainMode.AUTO,
                                onClick = {},
                                horizontalPadding = 12.dp,
                                modifier = Modifier.widthIn(min = 72.dp),
                            )
                        }
                    }
                }
            }
        }

        val expectedAutoByLocale = mapOf(
            "en" to "Auto (System)",
            "fr" to "Automatique (Système)",
            "de" to "Automatisch (System)",
            "es" to "Automático (Sistema)",
            "ru" to "Авто (система)",
        )
        val staticLabels = listOf("English", "Français", "Deutsch", "Español", "Русский", "Off", "Track", "Album", "Auto")

        for ((locale, autoLabel) in expectedAutoByLocale) {
            for (scale in fontScales) {
                activeLocale = locale
                activeScale = scale
                composeRule.waitForIdle()
                assertTextFitsWithoutOverflow(autoLabel, locale, scale)
                staticLabels.forEach { label ->
                    assertTextFitsWithoutOverflow(label, locale, scale)
                }
            }
        }
    }
}
