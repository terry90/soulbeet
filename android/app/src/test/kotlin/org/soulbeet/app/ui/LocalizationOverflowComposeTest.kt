package org.soulbeet.app.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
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
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DiscoveryHistoryState
import org.soulbeet.app.R
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.data.FavoriteEraPortraitUi
import org.soulbeet.app.data.ListeningStylePortraitUi
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.data.YourSoundPortraitUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.DiscoveryCurationRow
import org.soulbeet.app.ui.screens.Appearance
import org.soulbeet.app.ui.screens.AutomaticDownloads
import org.soulbeet.app.ui.screens.CarControls
import org.soulbeet.app.ui.screens.CompactTriageStrip
import org.soulbeet.app.ui.screens.DailyMixSegmentedSwitch
import org.soulbeet.app.ui.screens.DailyMixTab
import org.soulbeet.app.ui.screens.DownloadQuality
import org.soulbeet.app.ui.screens.EndlessFeelSelector
import org.soulbeet.app.ui.screens.ListeningHistory
import org.soulbeet.app.ui.screens.NowPlayingUtilityStrip
import org.soulbeet.app.ui.screens.OnboardingScreen
import org.soulbeet.app.ui.screens.QueueSettings
import org.soulbeet.app.ui.screens.SettingsEndlessFeelChips
import org.soulbeet.app.ui.screens.StorageLimit
import org.soulbeet.app.ui.screens.VolumeSettings
import org.soulbeet.app.ui.screens.VolumeSwitch
import org.soulbeet.app.ui.screens.YourSoundView
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.media.ENDLESS_FEEL_BALANCED
import org.soulbeet.media.LocalizedContext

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

        fun familiar(locale: String) = LocalizedContext.wrap(ApplicationProvider.getApplicationContext(), locale)
            .getString(R.string.android_endless_feel_tight)
        val expectedByLocale = mapOf(
            "en" to listOf("Devices", "Lyrics", "Queue", familiar("en"), "Balanced", "Adventurous"),
            "fr" to listOf("Appareils", "Paroles", "File", familiar("fr"), "Équilibré", "Audacieux"),
            "de" to listOf("Geräte", "Songtexte", "Liste", familiar("de"), "Ausgewogen", "Entdecker"),
            "es" to listOf("Dispositivos", "Letras", "Cola", familiar("es"), "Equilibrado", "Aventurero"),
            "ru" to listOf("Устройства", "Текст", "Очередь", familiar("ru"), "Баланс", "Смелее"),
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

    @Test
    fun settingsPagesWrapInEveryLanguageAndAtDoubleFontSize() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1f)
        var width by mutableStateOf(360.dp)
        val state = AppUiState(config = PersistedAppConfig(cacheMaxAudioBytes = 4L shl 30))
        val history = DiscoveryHistoryState(
            FfiDiscoveryHistory("https://music.test", "user", "session", false, 1L),
            loading = false,
        )
        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                Column(
                    Modifier.width(width).verticalScroll(rememberScrollState()).padding(horizontal = 20.dp),
                    verticalArrangement = Arrangement.spacedBy(16.dp),
                ) {
                    Appearance(state, {}, {})
                    VolumeSwitch(state, {})
                    SettingsEndlessFeelChips(ENDLESS_FEEL_BALANCED, {})
                    CarControls(state.config.librarySecondaryAction, {})
                    VolumeSettings(state, {}, {})
                    QueueSettings(state, {}, {}, {}, {})
                    ListeningHistory(history, false, {}, {})
                    StorageLimit(state, false, {}, {})
                    DownloadQuality(state, {})
                    AutomaticDownloads(state, {}, {}, {}, {}, {})
                }
            }
        }
        for (locale in LocalizedContext.SUPPORTED_LOCALES) {
            for ((size, scale) in listOf(360.dp to 1f, 360.dp to 1.3f, 320.dp to 2f, 360.dp to 2f)) {
                activeLocale = locale
                activeScale = scale
                width = size
                composeRule.waitForIdle()
                val nodes = composeRule.onAllNodes(
                    SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult),
                    useUnmergedTree = true,
                ).fetchSemanticsNodes()
                assertTrue("Expected all settings pages to be composed", nodes.size > 40)
                nodes.forEach { node ->
                    val layouts = mutableListOf<TextLayoutResult>()
                    node.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(layouts)
                    layouts.forEach { layout ->
                        val label = layout.layoutInput.text.text
                        val hint = "[$locale at ${size.value}dp, ${scale}x] $label, size ${layout.size}"
                        assertFalse(hint, layout.didOverflowHeight)
                        for (line in 0 until layout.lineCount) {
                            assertFalse(hint, layout.isLineEllipsized(line))
                            val lineWidth = layout.getLineRight(line) - layout.getLineLeft(line)
                            assertTrue("$hint, line $line width $lineWidth", lineWidth <= layout.size.width + 1f)
                        }
                    }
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
                    connecting = null,
                    failed = null,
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
            "ru" to listOf("Ваш звук", "Микс", "62% Привычное", "38% Открытия", "Любимые эпохи", "Нажмите для микса", "1990s", "42% · 410"),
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

    private val samplePick = TriageCardItem(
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

    @Test
    fun compactTriageStripFitsWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                Box(modifier = Modifier.padding(horizontal = 16.dp)) {
                    CompactTriageStrip(
                        item = samplePick,
                        artAuthority = "org.soulbeet.app.art",
                        isPlaying = false,
                        pressEndsPreview = false,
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

    @Test
    fun theButtonOfThePickThatPlaysSaysWhatAPressDoes() {
        var ends by mutableStateOf(false)
        composeRule.setContent {
            LocalizedViewport(localeTag = "en", fontScale = 1f) {
                CompactTriageStrip(
                    item = samplePick,
                    artAuthority = "org.soulbeet.app.art",
                    isPlaying = true,
                    pressEndsPreview = ends,
                    isActionInFlight = false,
                    canSkip = true,
                    onPreview = {},
                    onDrop = {},
                    onKeep = {},
                    onSkip = {},
                )
            }
        }
        composeRule.onNodeWithContentDescription("Pause preview", useUnmergedTree = true).assertIsDisplayed()
        ends = true
        composeRule.onNodeWithContentDescription("Stop preview", useUnmergedTree = true).assertIsDisplayed()
    }

    @Test
    fun starredActionBarFitsWithoutOverflowAcrossAllLocalesAndFontScales() {
        var activeLocale by mutableStateOf("en")
        var activeScale by mutableFloatStateOf(1.0f)

        composeRule.setContent {
            LocalizedViewport(localeTag = activeLocale, fontScale = activeScale) {
                Box(modifier = Modifier.padding(horizontal = 16.dp)) {
                    org.soulbeet.app.ui.screens.StarredActionBar(
                        trackCount = 42,
                        onPlayAll = {},
                        onShuffle = {},
                    )
                }
            }
        }

        val expectedByLocale = mapOf(
            "en" to Pair("Play All", "Shuffle"),
            "fr" to Pair("Tout lire", "Aléatoire"),
            "de" to Pair("Alle abspielen", "Zufall"),
            "es" to Pair("Reproducir todo", "Aleatorio"),
            "ru" to Pair("Слушать все", "Перемешать"),
        )

        for ((locale, pair) in expectedByLocale) {
            val (playAllLabel, shuffleLabel) = pair
            for (scale in fontScales) {
                activeLocale = locale
                activeScale = scale
                composeRule.waitForIdle()
                assertTextFitsWithoutOverflow(playAllLabel, locale, scale)
                assertTextFitsWithoutOverflow(shuffleLabel, locale, scale)
            }
        }
    }
}
