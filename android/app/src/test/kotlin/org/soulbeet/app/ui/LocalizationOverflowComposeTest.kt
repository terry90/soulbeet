package org.soulbeet.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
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
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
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
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.data.FavoriteEraPortraitUi
import org.soulbeet.app.data.ListeningStylePortraitUi
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.data.YourSoundPortraitUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.DiscoveryCurationRow
import org.soulbeet.app.ui.screens.CompactTriageStrip
import org.soulbeet.app.ui.screens.DailyMixSegmentedSwitch
import org.soulbeet.app.ui.screens.DailyMixTab
import org.soulbeet.app.ui.screens.EndlessFeelSelector
import org.soulbeet.app.ui.screens.NowPlayingUtilityStrip
import org.soulbeet.app.ui.screens.OnboardingScreen
import org.soulbeet.app.ui.screens.SegmentedOptionChip
import org.soulbeet.app.ui.screens.SettingsAutoSecondaryActionChips
import org.soulbeet.app.ui.screens.SettingsEndlessFeelChips
import org.soulbeet.app.ui.screens.SettingsStreamingQualityChips
import org.soulbeet.app.ui.screens.YourSoundView
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.media.ENDLESS_FEEL_BALANCED
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.OfflineSyncWorker
import org.soulbeet.media.ReplayGainMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h640dp-xxhdpi")
class LocalizationOverflowComposeTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val fontScales = listOf(1.0f, 1.15f, 1.3f)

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
            "fr" to listOf("Appareils", "Paroles", "File", "Fidèle", "Équilibré", "Audacieux"),
            "de" to listOf("Geräte", "Songtexte", "Liste", "Nah", "Ausgewogen", "Entdecker"),
            "es" to listOf("Dispositivos", "Letras", "Cola", "Fiel", "Equilibrado", "Aventurero"),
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
    fun narrowPlayerKeepsAllThreeActionsAtDoubleFontSize() {
        val clicks = mutableListOf<String>()
        composeRule.setContent {
            LocalizedViewport(localeTag = "de", fontScale = 2f) {
                NowPlayingUtilityStrip(
                    deviceLabel = null,
                    isRemote = false,
                    isConnectConnected = true,
                    showLyricsPanel = false,
                    queueCount = 1234,
                    showQueueCount = true,
                    onOpenConnect = { clicks += "devices" },
                    onToggleLyrics = { clicks += "lyrics" },
                    onOpenQueue = { clicks += "queue" },
                    modifier = Modifier.width(275.dp),
                )
            }
        }
        listOf("Geräte", "Songtexte", "Liste (1234)").forEach { label ->
            composeRule.onNodeWithContentDescription(label)
                .assertIsDisplayed().assertWidthIsAtLeast(48.dp).performClick()
        }
        composeRule.runOnIdle { assertTrue(clicks == listOf("devices", "lyrics", "queue")) }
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
                                label = modeOption.localizedLabel(),
                                selected = modeOption == ReplayGainMode.AUTO,
                                onClick = {},
                                horizontalPadding = 12.dp,
                                modifier = Modifier.widthIn(min = 72.dp),
                            )
                        }
                    }

                    SettingsStreamingQualityChips(
                        activeQualityKey = OfflineSyncWorker.PROFILE_AUTO,
                        onSelectQualityProfile = {},
                    )

                    SettingsEndlessFeelChips(
                        endlessFeel = ENDLESS_FEEL_BALANCED,
                        onSelectEndlessFeel = {},
                    )

                    SettingsAutoSecondaryActionChips(
                        selectedAction = LibrarySecondaryAction.START_RADIO,
                        onSelectAction = {},
                    )
                }
            }
        }

        val expectedByLocale = mapOf(
            "en" to listOf("Auto (System)", "Off", "Track", "Album", "Auto", "Opus 160", "Lossless", "Tight", "Balanced", "Adventurous", "1★ & Skip", "Track Radio"),
            "fr" to listOf("Automatique (Système)", "Désactivé", "Titre", "Album", "Auto", "Opus 160", "Lossless", "Fidèle", "Équilibré", "Audacieux", "1★ et ignorer", "Radio du titre"),
            "de" to listOf("Automatisch (System)", "Aus", "Titel", "Album", "Auto", "Opus 160", "Lossless", "Nah", "Ausgewogen", "Entdecker", "1★ & Weiter", "Titel-Radio"),
            "es" to listOf("Automático (Sistema)", "No", "Canción", "Álbum", "Auto", "Opus 160", "Lossless", "Fiel", "Equilibrado", "Aventurero", "1★ y saltar", "Radio de canción"),
            "ru" to listOf("Авто (система)", "Выкл", "Трек", "Альбом", "Авто", "Opus 160", "Lossless", "Точнее", "Баланс", "Смелее", "1★ и дальше", "Радио по треку"),
        )
        val staticLabels = listOf("English", "Français", "Deutsch", "Español", "Русский")

        for ((locale, localizedLabels) in expectedByLocale) {
            for (scale in fontScales) {
                activeLocale = locale
                activeScale = scale
                composeRule.waitForIdle()
                localizedLabels.forEach { label ->
                    // Note: "Auto" / "Авто" appears in both ReplayGain and Streaming Quality rows; verify first node fits.
                    val nodes = composeRule.onAllNodesWithText(label, useUnmergedTree = true)
                    val rootBounds = composeRule.onNodeWithTag("viewport_root").fetchSemanticsNode().boundsInRoot
                    val count = nodes.fetchSemanticsNodes().size
                    assertTrue("[$locale @ ${scale}x] expected '$label' to be present", count >= 1)
                    for (idx in 0 until count) {
                        val node = nodes[idx]
                        node.assertIsDisplayed()
                        val semanticsNode = node.fetchSemanticsNode()
                        val bounds = semanticsNode.boundsInRoot
                        assertTrue("[$locale @ ${scale}x] '$label'[$idx] left overflow", bounds.left >= rootBounds.left - 1f)
                        assertTrue("[$locale @ ${scale}x] '$label'[$idx] right overflow", bounds.right <= rootBounds.right + 1f)
                        val layoutResults = mutableListOf<TextLayoutResult>()
                        semanticsNode.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(layoutResults)
                        if (layoutResults.isNotEmpty()) {
                            val layout = layoutResults.first()
                            val lastLine = (layout.lineCount - 1).coerceAtLeast(0)
                            val ellipsized = layout.lineCount > 0 && layout.isLineEllipsized(lastLine)
                            assertFalse("[$locale @ ${scale}x] '$label'[$idx] ellipsized", ellipsized)
                        }
                    }
                }
                staticLabels.forEach { label ->
                    assertTextFitsWithoutOverflow(label, locale, scale)
                }
            }
        }
    }

    @OptIn(ExperimentalLayoutApi::class)
    @Test
    fun discoverHeaderAndDailyMixSwitchFitWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                val colors = LocalSoulbeetColors.current
                val type = LocalSoulbeetTypography.current
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.android_nav_discover),
                            style = type.titleLg,
                            color = colors.textPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.align(Alignment.CenterVertically),
                        )
                        Text(
                            text = stringResource(R.string.android_discover_taste_weather_pill, "FR", "65"),
                            style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                            color = colors.accentText,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.align(Alignment.CenterVertically),
                        )
                    }

                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.android_home_daily_mixes),
                            style = type.body.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textSecondary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier
                                .align(Alignment.CenterVertically)
                                .padding(end = 8.dp),
                        )
                        DailyMixSegmentedSwitch(
                            selected = DailyMixTab.CORE,
                            specialtyCount = 4,
                            onSelect = {},
                            modifier = Modifier.align(Alignment.CenterVertically),
                        )
                    }
                }
            }
        }

        val expectedByLocale = mapOf(
            "en" to listOf("Discover", "Daily Mixes", "Core", "Specialty (4)"),
            "fr" to listOf("Découvrir", "Mix du jour", "Essentiels", "Thèmes (4)"),
            "de" to listOf("Entdecken", "Daily Mixes", "Kern", "Spezial (4)"),
            "es" to listOf("Descubrir", "Mix diarios", "Base", "Especial (4)"),
            "ru" to listOf("Обзор", "Миксы дня", "Основные", "Темы (4)"),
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
    fun onboardingPrimaryActionsFitWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                OnboardingScreen(
                    initialServerUrl = "https://music.example.com",
                    isConnecting = false,
                    errorMessage = null,
                    onConnectPassword = { _, _, _ -> },
                    onConnectToken = { _, _, _ -> },
                )
            }
        }

        val expectedByLocale = mapOf(
            "en" to listOf("Scan QR Code", "Enter Pairing Code"),
            "fr" to listOf("Scanner le code QR", "Saisir le code"),
            "de" to listOf("QR-Code scannen", "Kopplungscode eingeben"),
            "es" to listOf("Escanear código QR", "Introducir código"),
            "ru" to listOf("Сканировать QR-код", "Ввести код привязки"),
        )

        for ((locale, labels) in expectedByLocale) {
            for (scale in fontScales) {
                activeLocale = locale
                activeScale = scale
                composeRule.waitForIdle()
                labels.forEach { label ->
                    composeRule.onNodeWithText(label, useUnmergedTree = true).performScrollTo()
                    assertTextFitsWithoutOverflow(label, locale, scale)
                }
            }
        }
    }

    @Test
    fun yourSoundEraBarFitsWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        val samplePortrait = YourSoundPortraitUi(
            totalTracks = 1420,
            totalPlays = 8920L,
            playedTracks = 980,
            favoritesCount = 164,
            exploredPct = 69,
            listeningStyle = ListeningStylePortraitUi(
                explorationBalance = 38,
                comfortPct = 62,
                label = "Balanced Explorer",
                editorialSummary = "You revisit favorites while steadily sampling new releases.",
            ),
            favoriteEras = listOf(
                FavoriteEraPortraitUi(1990, "1990s", 1990, 1999, 410, 42),
                FavoriteEraPortraitUi(2000, "2000s", 2000, 2009, 320, 33),
                FavoriteEraPortraitUi(2010, "2010s", 2010, 2019, 240, 25),
            ),
        )
        val sampleVibeState = VibeStudioUiState(
            portrait = samplePortrait,
        )

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                ) {
                    YourSoundView(
                        vibeState = sampleVibeState,
                        isOfflineOnly = false,
                        artAuthority = "org.soulbeet.app.art",
                        onOpenPlayAMood = {},
                        onJumpToEra = {},
                        onJumpToStyle = {},
                        onClickRisingArtist = {},
                        onRetryLoad = {},
                    )
                }
            }
        }

        val expectedByLocale = mapOf(
            "en" to listOf("Your Sound", "Mix", "62% Comfort", "38% Exploration", "Favorite Eras", "Tap any era to mix", "1990s", "42% · 410"),
            "fr" to listOf("ADN musical", "Mixer", "62% Confort", "38% Exploration", "Époques favorites", "Toucher pour mixer", "1990s", "42% · 410"),
            "de" to listOf("Musik-DNA", "Mixen", "62% Komfort", "38% Entdeckung", "Lieblingsären", "Tippen zum Mixen", "1990s", "42% · 410"),
            "es" to listOf("ADN musical", "Mezclar", "62% Confort", "38% Exploración", "Épocas favoritas", "Toca para mezclar", "1990s", "42% · 410"),
            "ru" to listOf("Музыкальная ДНК", "Микс", "62% Привычное", "38% Открытия", "Любимые эпохи", "Нажмите для микса", "1990s", "42% · 410"),
        )

        for ((locale, labels) in expectedByLocale) {
            for (scale in fontScales) {
                activeLocale = locale
                activeScale = scale
                composeRule.waitForIdle()
                labels.forEach { label ->
                    composeRule.onNodeWithText(label, useUnmergedTree = true).performScrollTo()
                    assertTextFitsWithoutOverflow(label, locale, scale)
                }
            }
        }
    }

    @Test
    fun compactTriageStripFitsWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        val sampleItem = TriageCardItem(
            discovery = FfiDiscoveryTrack(
                id = "disc-1",
                songId = "song-1",
                artist = "Khruangbin",
                title = "Time (You and I)",
                album = "Mordechai",
                folderPath = null,
                profileSlug = "fresh_picks",
                mixSlug = "weekly_radar",
                status = "pending",
                createdAt = "2026-12-01T12:00:00Z",
                expiresAt = null,
                reasonJson = null,
                excludeFromCoreTaste = false,
                updatedAt = 1_700_000_000L,
            ),
            track = null,
            isOfflineCached = false,
        )

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                Box(modifier = Modifier.padding(horizontal = 16.dp)) {
                    CompactTriageStrip(
                        item = sampleItem,
                        artAuthority = "org.soulbeet.app.art",
                        isPlaying = false,
                        isActionInFlight = false,
                        canSkip = true,
                        onPreview = {},
                        onDrop = {},
                        onKeep = {},
                        onSkip = {},
                    )
                }
            }
        }

        val expectedByLocale = mapOf(
            "en" to Triple("Drop", "Keep", "Skip"),
            "fr" to Triple("Ignorer", "Garder", "Passer"),
            "de" to Triple("Verwerfen", "Behalten", "Überspringen"),
            "es" to Triple("Descartar", "Guardar", "Saltar"),
            "ru" to Triple("Убрать", "Оставить", "Дальше"),
        )

        for ((locale, triple) in expectedByLocale) {
            val (dropLabel, keepLabel, skipCd) = triple
            for (scale in fontScales) {
                activeLocale = locale
                activeScale = scale
                composeRule.waitForIdle()
                assertTextFitsWithoutOverflow(dropLabel, locale, scale)
                assertTextFitsWithoutOverflow(keepLabel, locale, scale)
                composeRule.onNodeWithContentDescription(skipCd, useUnmergedTree = true).assertIsDisplayed()
            }
        }
    }
}
