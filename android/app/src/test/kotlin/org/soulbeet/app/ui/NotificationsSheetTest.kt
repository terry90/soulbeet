package org.soulbeet.app.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Column
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.width
import androidx.compose.ui.unit.Density
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.remember
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.onNodeWithTag
import org.soulbeet.app.ui.screens.InboxStatus
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.INBOX_PAGE
import org.soulbeet.app.Inbox
import org.soulbeet.app.InboxHeader
import org.soulbeet.app.InboxTrouble
import org.soulbeet.app.InboxWrite
import org.soulbeet.app.LiveShares
import org.soulbeet.app.R
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.sharedSong
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.AlertBlock
import org.soulbeet.app.ui.screens.LiveShareCard
import org.soulbeet.app.ui.screens.NotificationActions
import org.soulbeet.app.ui.screens.NotificationSettings
import org.soulbeet.app.ui.screens.NotificationsSheet
import org.soulbeet.core.FfiNotificationListPage
import org.soulbeet.core.FfiUserNotification
import java.time.Duration
import java.time.Instant
import kotlin.math.abs

/** SOULBEET_SCREENSHOT_DIR saves the sheet, the card and the switch in their states. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class NotificationsSheetTest {
    @get:Rule val compose = createComposeRule()

    private var inbox by mutableStateOf(Inbox())
    private var offline by mutableStateOf(OfflineShown.ONLINE)
    private val asked = mutableListOf<String>()

    private fun ago(minutes: Long) = Instant.now().minus(Duration.ofMinutes(minutes)).toString()

    private val messages by lazy {
        listOf(
            sharedSong("4", "Night Garden", isAlbum = true, createdAt = ago(4), songs = 9u),
            sharedSong("3", "Cold Frame", sender = "Theo", artist = "Static Harbor", songs = 3u, createdAt = ago(60)),
            sharedSong("2", "Greenhouse Radio", createdAt = ago(60 * 24), unread = false),
            sharedSong("1", "Moth Lantern", sender = "Theo", artist = "Static Harbor", createdAt = ago(60 * 24 * 3), unread = false),
        )
    }

    private fun text(id: Int, vararg args: Any) =
        InstrumentationRegistry.getInstrumentation().targetContext.getString(id, *args)

    private fun listed(messages: List<FfiUserNotification>): Inbox {
        val (asking, look) = Inbox().look()
        val page = FfiNotificationListPage(
            messages.take(INBOX_PAGE), messages.count { it.readAt == null }.toULong(), null, messages.firstOrNull()?.id,
        )
        return asking.listed(look, page).first
    }

    private fun Inbox.refused(step: Inbox.() -> Pair<Inbox, InboxWrite>?): Inbox {
        val (asked, write) = step()!!
        return asked.refuse(write)
    }

    private fun show() {
        compose.setContent {
            SoulbeetTheme {
                NotificationsSheet(
                    inbox = inbox, offline = offline, artAuthority = "test.art", notice = null, onDismissNotice = {},
                    actions = NotificationActions(
                        close = { asked += "close" }, markAllRead = { asked += "all" }, retry = { asked += "retry" },
                        open = { asked += "open ${it.id}" }, dismiss = { asked += "dismiss $it" },
                        goOnline = { asked += "online" },
                    ),
                )
            }
        }
        compose.focusSheet()
    }

    private fun put(next: Inbox) {
        inbox = next
        // A press right after a change does not count.
        ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
        compose.waitForIdle()
    }

    private fun bounds(matcher: SemanticsMatcher, unmerged: Boolean = false): DpRect =
        compose.onNode(matcher, useUnmergedTree = unmerged).getUnclippedBoundsInRoot()

    private fun assertAt(what: String, expected: Dp, actual: Dp) =
        assertTrue("$what: $actual, not $expected", abs((expected - actual).value) < 0.6f)

    private val width get() = RuntimeEnvironment.getApplication().resources.configuration.screenWidthDp.dp

    @Test
    fun everyRowKeepsToOneMargin() {
        inbox = listed(messages)
        show()
        compose.saveScreen("inbox")

        assertAt("title", 16.dp, bounds(isHeading()).left)
        val close = bounds(hasContentDescription(text(R.string.android_common_close)))
        assertAt("end of the target of Close", width + 1.dp, close.right)
        assertAt("target of Close", 48.dp, close.height)

        val titles = listOf("Night Garden", "Cold Frame and 2 more", "Greenhouse Radio", "Moth Lantern")
            .map { bounds(hasText(it), unmerged = true) }
        titles.forEach { assertAt("text beside the cover", 72.dp, it.left) }
        titles.zipWithNext { a, b -> assertAt("height of a row", 86.dp, b.top - a.top) }

        val dots = bounds(hasContentDescription(text(R.string.android_common_more_options_item_cd, "Night Garden")))
        assertAt("end of the target of the dots", width, dots.right)
        assertAt("target of the dots", 48.dp, dots.height)
        assertAt("dots beside the middle of the row", (titles[0].top + titles[0].bottom) / 2, (dots.top + dots.bottom) / 2)

        compose.onNode(hasText("Mina shared an album") and hasText("Night Garden")).assertIsDisplayed()
        compose.onNode(hasText("Theo shared 3 songs") and hasText(" · 1 hour ago")).assertIsDisplayed()
        compose.onNode(hasText("Night Garden") and hasStateDescription("Unread")).assertIsDisplayed()
        compose.onNode(hasText("Greenhouse Radio") and hasStateDescription("Unread")).assertDoesNotExist()
        compose.onNode(hasText("Greenhouse Radio") and hasText(" · yesterday")).assertIsDisplayed()
    }

    /** Neither the title nor Close nor a row moves, whatever the header says. */
    private fun theHeaderHoldsStill(name: String) {
        val opened = listed(messages)
        inbox = opened
        show()
        fun places() = listOf(
            bounds(isHeading()),
            bounds(hasContentDescription(text(R.string.android_common_close))),
            bounds(hasText("Greenhouse Radio"), unmerged = true),
        )
        val before = places()
        compose.saveScreen("$name-unread")
        val states = linkedMapOf(
            "marking" to opened.readAll()!!.first,
            "failed" to opened.refused { readAll() },
            "read-failed" to opened.refused { read("4") },
            "dismiss-failed" to opened.refused { dismiss("4") },
            "list-failed" to opened.look().let { (asking, look) -> asking.notListed(look) },
            "marked" to opened.readAll()!!.let { (asking, write) -> asking.confirm(write, 0)!!.first },
        )
        for ((state, next) in states) {
            put(next)
            assertEquals("$name $state", before, places())
            compose.saveScreen("$name-$state")
            val title = before[0].right
            (next.header as? InboxHeader.Failed)?.let {
                val retry = bounds(hasContentDescription(text(R.string.android_common_retry)))
                assertTrue("Retry stands on the title", retry.left >= title + 12.dp)
                assertTrue("Retry stands on Close", retry.right <= before[1].left + 0.6.dp)
            }
        }
    }

    @Test fun theHeaderHoldsStillInEnglish() = theHeaderHoldsStill("en-390")

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theHeaderHoldsStillOnASmallPhone() = theHeaderHoldsStill("en-320")

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun theHeaderHoldsStillInGerman() = theHeaderHoldsStill("de-390")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theHeaderHoldsStillInGermanOnASmallPhone() = theHeaderHoldsStill("de-320")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun theHeaderHoldsStillInRussian() = theHeaderHoldsStill("ru-390")

    /** The header alone: the sheet is a window of its own, with its own input mode. */
    @Test
    @OptIn(ExperimentalComposeUiApi::class)
    fun aRefusalKeepsTheFocusOnTheCommandAndSuccessGivesItToClose() {
        val opened = listed(messages)
        inbox = opened
        lateinit var input: InputModeManager
        compose.setContent {
            input = LocalInputModeManager.current
            Page {
                val close = remember { FocusRequester() }
                Row {
                    InboxStatus(
                        header = inbox.header, onMarkAllRead = { asked += "all" }, onRetry = { asked += "retry" },
                        thenFocus = close, modifier = Modifier.width(240.dp),
                    )
                    Box(Modifier.size(48.dp).focusRequester(close).clickable {}.testTag("close"))
                }
            }
        }
        // With a keyboard, as a touch takes the focus away.
        compose.runOnIdle { input.requestInputMode(InputMode.Keyboard) }
        val command = { compose.onNodeWithContentDescription(text(R.string.notifications_mark_all_read)) }
        command().performSemanticsAction(SemanticsActions.RequestFocus)
        command().performSemanticsAction(SemanticsActions.OnClick)
        command().assertIsFocused().performSemanticsAction(SemanticsActions.OnClick)
        assertEquals("The second press lands on what comes next", listOf("all"), asked)

        put(opened.refused { readAll() })
        compose.onNode(hasContentDescription("Couldn’t mark all as read.")).assertExists()
        compose.onNodeWithContentDescription("Retry").assertIsFocused().performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(listOf("all", "retry"), asked)

        val (asking, write) = opened.readAll()!!
        put(asking)
        put(asking.confirm(write, 0)!!.first)
        compose.onNodeWithTag("close").assertIsFocused()
        compose.onNode(hasContentDescription("All notifications marked as read.")).assertExists()
    }

    /** The way back stands in place of what cannot work without the server, and no row moves. */
    private fun offlineOnlyHasTheWayBack(name: String) {
        inbox = listed(messages)
        show()
        val markAll = hasContentDescription(text(R.string.notifications_mark_all_read))
        val retry = hasContentDescription(text(R.string.android_common_retry))
        val word = text(org.soulbeet.media.R.string.player_go_online)
        val goOnline = hasClickAction() and (hasText(word) or hasContentDescription(word, substring = true))
        fun places() = listOf(
            bounds(isHeading()),
            bounds(hasContentDescription(text(R.string.android_common_close))),
            bounds(hasText("Greenhouse Radio"), unmerged = true),
        )
        val before = places()
        fun change(next: OfflineShown) {
            offline = next
            put(inbox)
        }

        change(OfflineShown.ON)
        compose.saveScreen("$name-offline")
        assertEquals(name, before, places())
        compose.onNode(markAll).assertDoesNotExist()
        val pair = bounds(goOnline)
        assertTrue("$name: $pair", pair.left >= before[0].right + 12.dp && pair.right <= before[1].left + 0.6.dp)
        assertTrue("$name: $pair", pair.width >= 48.dp && pair.height >= 48.dp)
        compose.onNode(goOnline).performClick()
        assertEquals(listOf("online"), asked)

        put(listed(messages).look().let { (asking, look) -> asking.notListed(look) })
        compose.onNode(retry).assertDoesNotExist()

        change(OfflineShown.GOING_ONLINE)
        compose.saveScreen("$name-connecting")
        assertEquals(name, before, places())
        inbox = listed(messages)
        change(OfflineShown.ONLINE)
        assertEquals(name, before, places())
        compose.onNode(markAll).performClick()
        assertEquals(listOf("online", "all"), asked)
    }

    @Test fun offlineOnlyHasTheWayBackInEnglish() = offlineOnlyHasTheWayBack("en-390")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun offlineOnlyHasTheWayBackInGermanOnASmallPhone() = offlineOnlyHasTheWayBack("de-320")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun offlineOnlyHasTheWayBackInRussian() = offlineOnlyHasTheWayBack("ru-390")

    @Test
    fun offlineOnlyHoldsDismissBackAndSaysWhy() {
        inbox = listed(messages)
        offline = OfflineShown.ON
        show()
        compose.onNodeWithContentDescription("More options for Night Garden").performClick()
        compose.onNodeWithText("Offline only is on.").assertIsDisplayed()
        compose.saveScreen("more-offline")
        compose.onNodeWithText("Dismiss").performClick()
        assertEquals(emptyList<String>(), asked)
    }

    private val longTitle = "The Long Way Home Through the Orchard, Past the Mill and Over the Frozen River, Pt. 2 (Live)"

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aLongTitleStandsWholeInTheList() {
        inbox = listed(listOf(sharedSong("2", longTitle), sharedSong("1", "Moth Lantern"), sharedSong("0", "Cold Frame")))
        show()
        compose.saveScreen("long-title")
        val title = layoutOf(compose.onNodeWithText(longTitle, useUnmergedTree = true).fetchSemanticsNode())
        assertTrue("${title.lineCount} rows", title.lineCount > 2 && !title.isCut())
        val dots = listOf("Moth Lantern", "Cold Frame").map {
            bounds(hasContentDescription(text(R.string.android_common_more_options_item_cd, it))).top
        }
        assertAt("height of the other rows", 86.dp, dots[1] - dots[0])
    }

    private fun TextLayoutResult.isCut() = hasVisualOverflow || (0 until lineCount).any { isLineEllipsized(it) }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theCardCutsOnlyALongTitleAndOnlyAfterThreeRows() {
        val sender = "Maximiliana Featherstonehaugh-Cholmondeley of the Upper Orchard"
        compose.setContent {
            Page { LiveShareCard(LiveShares(sharedSong("9", "$longTitle $longTitle", sender = sender)), {}, {}) }
        }
        compose.saveScreen("card-long")
        val sentence = layoutOf(compose.onNodeWithText(sender, substring = true, useUnmergedTree = true).fetchSemanticsNode())
        assertTrue("The sentence is cut", !sentence.isCut())
        val music = layoutOf(compose.onNodeWithText(longTitle, substring = true, useUnmergedTree = true).fetchSemanticsNode())
        assertEquals(3 to true, music.lineCount to music.isCut())
    }

    @Test
    fun moreHoldsDismissAndTheNextRowTakesTheFocus() {
        inbox = listed(messages)
        show()
        compose.onNodeWithContentDescription("More options for Night Garden").performClick()
        compose.onNodeWithText("Dismiss").assertIsDisplayed()
        compose.saveScreen("more")
        compose.onNodeWithText("Dismiss").performClick()
        assertEquals(listOf("dismiss 4"), asked)

        inbox = inbox.dismiss("4")!!.first
        compose.waitForIdle()
        compose.onNode(hasText("Night Garden")).assertDoesNotExist()
        compose.onNode(hasText("Cold Frame and 2 more")).performClick()
        assertEquals("It moved up right under the finger", listOf("dismiss 4"), asked)
        ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
        compose.onNode(hasText("Cold Frame and 2 more")).performClick()
        assertEquals(listOf("dismiss 4", "open 3"), asked)
    }

    @Test
    fun aNewMessageShowsAtTheTopButLeavesAScrolledListAlone() {
        val many = List(30) { sharedSong("${30 - it}", "Song ${30 - it}") }
        inbox = listed(many)
        show()
        put(inbox.arrived(sharedSong("31", "Wisteria")).first)
        compose.onNode(hasText("Wisteria")).assertIsDisplayed()

        compose.onNode(hasScrollToIndexAction()).performScrollToIndex(6)
        val before = bounds(hasText("Song 25"), unmerged = true)
        put(inbox.arrived(sharedSong("32", "Second Nature")).first)
        assertEquals(before, bounds(hasText("Song 25"), unmerged = true))
    }

    @Test
    fun loadingFailingAndHavingNothingAreThreeThings() {
        show()
        compose.onNodeWithText("Loading notifications…").assertIsDisplayed()
        compose.saveScreen("loading")
        val title = bounds(isHeading())

        val (asking, look) = Inbox().look()
        put(asking.notListed(look))
        compose.onNodeWithText("Couldn’t load your notifications").assertIsDisplayed()
        compose.saveScreen("load-failed")
        assertEquals(title, bounds(isHeading()))
        compose.onNodeWithText("Retry").performClick()
        assertEquals(listOf("retry"), asked)

        put(listed(emptyList()))
        compose.onNodeWithText("All caught up").assertIsDisplayed()
        compose.saveScreen("empty")
        assertEquals(title, bounds(isHeading()))

        inbox = Inbox()
        offline = OfflineShown.ON
        compose.waitForIdle()
        compose.saveScreen("offline")
        assertEquals(title, bounds(isHeading()))
        compose.onNodeWithText(text(org.soulbeet.media.R.string.player_go_online)).performClick()
        assertEquals(listOf("retry", "online"), asked)
        offline = OfflineShown.GOING_ONLINE
        compose.onNodeWithText("Connecting...").performClick()
        assertEquals("one press is enough", listOf("retry", "online"), asked)
    }

    private val ages = mapOf(
        "en" to listOf("just now", "1 min ago", "4 min ago", "1 hour ago", "3 hours ago", "yesterday", "5 days ago"),
        "de" to listOf(
            "gerade eben", "vor 1 Minute", "vor 4 Minuten", "vor 1 Stunde", "vor 3 Stunden", "gestern", "vor 5 Tagen",
        ),
        "es" to listOf("ahora mismo", "hace 1 min", "hace 4 min", "hace 1 hora", "hace 3 horas", "ayer", "hace 5 días"),
        "fr" to listOf(
            "à l'instant", "il y a 1 min", "il y a 4 min", "il y a 1 heure", "il y a 3 heures", "hier", "il y a 5 jours",
        ),
        "ru" to listOf(
            "только что", "1 мин назад", "4 мин назад", "1 час назад", "3 часа назад", "вчера", "5 дней назад",
        ),
    )

    private fun agesRead(locale: String) {
        val said = mutableListOf<String>()
        val now = Instant.parse("2026-03-20T12:00:00Z")
        compose.setContent {
            said.clear()
            listOf(0L, 1, 4, 60, 3 * 60, 24 * 60, 5 * 24 * 60, 15 * 24 * 60).forEach {
                said += shareAge(now.minus(Duration.ofMinutes(it)).toString(), now.toEpochMilli())
            }
        }
        compose.waitForIdle()
        assertEquals(ages[locale], said.dropLast(1))
        assertTrue(said.last(), "5" in said.last() && "2026" in said.last())
    }

    @Test fun agesReadInEnglish() = agesRead("en")

    @Test
    @Config(qualifiers = "de")
    fun agesReadInGerman() = agesRead("de")

    @Test
    @Config(qualifiers = "es")
    fun agesReadInSpanish() = agesRead("es")

    @Test
    @Config(qualifiers = "fr")
    fun agesReadInFrench() = agesRead("fr")

    @Test
    @Config(qualifiers = "ru")
    fun agesReadInRussian() = agesRead("ru")

    @Composable
    private fun Page(content: @Composable () -> Unit) = SoulbeetTheme {
        Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) { content() }
    }

    /** The dots, the number and the card share one colour. */
    @Test
    fun theBellCountsInTheAccentColour() {
        var solid = 0
        var leaf = 0
        compose.setContent {
            Page {
                solid = LocalSoulbeetColors.current.accentSolid.toArgb()
                leaf = LocalSoulbeetColors.current.leafSolid.toArgb()
                SoulbeetTopAppBar("Home", OfflineShown.ONLINE, 2, 0, 0, false, false, {}, {}, {}, {}, {})
            }
        }
        compose.saveScreen("bell")
        compose.waitForIdle()
        val drawn = compose.drawScreen()
        val pixels = IntArray(drawn.width * drawn.height)
        drawn.getPixels(pixels, 0, drawn.width, 0, 0, drawn.width, drawn.height)
        assertTrue("The number stands on the accent", pixels.count { it == solid } > 100)
        assertTrue("Nothing in the bar is green", pixels.none { it == leaf })
    }

    @Test
    fun theCardOpensWhatCame() {
        var live by mutableStateOf(LiveShares(messages[0]))
        compose.setContent { Page { LiveShareCard(live, { asked += "open" }, { asked += "hide" }) } }
        compose.onNodeWithText("Night Garden · Hollow Pines", useUnmergedTree = true).assertIsDisplayed()
        compose.saveScreen("card")
        compose.onNodeWithText("View").performClick()
        compose.onNodeWithContentDescription(text(R.string.android_share_dismiss_banner_cd)).performClick()
        assertEquals(listOf("open", "hide"), asked)

        val before = bounds(hasText("View"))
        live = LiveShares(messages[1], count = 2, oneSender = false)
        compose.waitForIdle()
        compose.onNodeWithText("2 new notifications", useUnmergedTree = true).assertIsDisplayed()
        compose.saveScreen("card-two")
        // Longer words make the card higher, the buttons keep their side.
        assertEquals(before.left to before.right, bounds(hasText("View")).let { it.left to it.right })
    }

    /** One message, several from one sender and several from more, at normal and twice the size. */
    private fun theCardNeverCutsOurWords() {
        val long = sharedSong("9", "Moth Lantern", sender = "Lena", artist = "Static Harbor")
        var live by mutableStateOf(LiveShares(long))
        var scale by mutableStateOf(1f)
        compose.setContent {
            val density = LocalDensity.current
            CompositionLocalProvider(LocalDensity provides Density(density.density, scale)) {
                Page { LiveShareCard(live, { asked += "open" }, { asked += "hide" }) }
            }
        }
        val view = hasContentDescription(text(R.string.notifications_view)) and hasClickAction()
        val hide = hasContentDescription(text(R.string.android_share_dismiss_banner_cd))
        for (size in listOf(1f, 2f)) {
            for (shown in listOf(LiveShares(long), LiveShares(long, 3, true), LiveShares(long, 12, false))) {
                scale = size
                live = shown
                compose.waitForIdle()
                val case = "${shown.count} of ${if (shown.oneSender) "one" else "more"} at $size"
                val lines = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.Text), useUnmergedTree = true)
                    .fetchSemanticsNodes()
                    .filter { node -> node.config[SemanticsProperties.Text].none { it.text == text(R.string.notifications_view) } }
                assertEquals("$case: the two lines", 2, lines.size)
                for (line in lines) {
                    val result = layoutOf(line)
                    val words = result.layoutInput.text.text
                    // The title of the music ends after three rows, our own words never.
                    val whole = if (words == "Moth Lantern · Static Harbor") result.lineCount == 3 || !result.isCut() else !result.isCut()
                    assertTrue("$case: \"$words\" is cut", whole)
                }
                for (target in listOf(view, hide)) {
                    val box = bounds(target)
                    assertTrue("$case: $box", box.width >= 44.dp && box.height >= 44.dp)
                    assertTrue("$case: $box leaves the screen", box.left >= 0.dp && box.right <= width)
                }
            }
        }
        compose.onNode(view).performClick()
        assertEquals(listOf("open"), asked)
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theCardKeepsItsWordsInGerman() = theCardNeverCutsOurWords()

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun theCardKeepsItsWordsInRussian() = theCardNeverCutsOurWords()

    private fun alertSwitch(name: String) {
        var enabled by mutableStateOf(true)
        var block by mutableStateOf(AlertBlock.NONE)
        compose.setContent {
            Page {
                Column(Modifier.padding(16.dp)) {
                    NotificationSettings(
                        loaded = true, enabled = enabled, block = block, requestPermission = { asked += "ask" },
                        onToggle = { enabled = it }, openChannel = { asked += "channel" },
                        restoreFocus = false, onFocusRestored = {},
                    )
                    Text("below")
                }
            }
        }
        val switch = compose.onNode(isToggleable())
        val below = bounds(hasText("below"))
        switch.assertIsOn()
        compose.saveScreen("$name-alerts-on")
        switch.performClick()
        switch.assertIsOff()
        compose.saveScreen("$name-alerts-off")
        assertEquals("Turning it off asks nobody", emptyList<String>(), asked)

        block = AlertBlock.NOT_ASKED
        switch.assertIsOff()
        switch.performClick()
        assertEquals(true to listOf("ask"), enabled to asked)
        switch.assertIsOff()

        for (held in listOf(AlertBlock.APP, AlertBlock.CHANNEL)) {
            block = held
            switch.assertIsOff()
            compose.saveScreen("$name-alerts-${held.name.lowercase()}")
            assertEquals("$name $held", below, bounds(hasText("below")))
            asked.clear()
            compose.onNodeWithText(text(R.string.android_settings_open_android_settings)).performClick()
            assertEquals(listOf("ask"), asked)
        }
        compose.onNode(isToggleable() and hasText(text(R.string.android_settings_notif_channel_blocked))).assertExists()

        // The listener comes back with it allowed.
        block = AlertBlock.NONE
        switch.assertIsOn()
        asked.clear()
        compose.onNodeWithText(text(R.string.android_settings_notif_sound)).performClick()
        assertEquals(listOf("channel"), asked)
        assertEquals(below, bounds(hasText("below")))
    }

    @Test fun theAlertSwitchShowsOffWhileAndroidHoldsAlertsBack() = alertSwitch("en-390")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theAlertSwitchHoldsStillInGerman() = alertSwitch("de-320")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun theAlertSwitchHoldsStillInRussian() = alertSwitch("ru-390")
}
