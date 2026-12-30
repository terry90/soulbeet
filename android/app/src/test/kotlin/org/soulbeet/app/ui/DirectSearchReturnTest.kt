package org.soulbeet.app.ui

import android.os.Looper
import android.provider.Settings
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getAllSemanticsNodes
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.unit.dp
import androidx.core.view.children
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ActivityController
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowChoreographer
import org.soulbeet.app.DirectSearchUi
import org.soulbeet.app.FakeSourcePick
import org.soulbeet.app.SourcePickFor
import org.soulbeet.app.SourcePickUi
import org.soulbeet.app.pickCard
import org.soulbeet.app.pickSongs
import org.soulbeet.app.pickView
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.DirectSearchActions
import org.soulbeet.app.ui.screens.DirectSearchPage
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDirectService
import org.soulbeet.core.FfiPickNoAnswer
import org.soulbeet.core.FfiPickSongState
import org.soulbeet.core.FfiPickTarget
import java.time.Duration

/** Uses the frame clock of the app, as DownloadOptionsReturnTest does. */
@RunWith(RobolectricTestRunner::class)
@OptIn(ExperimentalComposeUiApi::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class DirectSearchReturnTest {
    private val searched = mutableListOf<String>()
    private val shown = mutableStateOf<SourcePickUi?>(null)

    @After
    fun rest() {
        ShadowChoreographer.setPaused(false)
        idle()
    }

    private fun idle() {
        Snapshot.sendApplyNotifications()
        repeat(40) { shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(16)) }
    }

    private fun roots(view: View): List<ViewRootForTest> = when (view) {
        is ViewRootForTest -> listOf(view)
        is ViewGroup -> view.children.toList().flatMap(::roots)
        else -> emptyList()
    }

    private fun ActivityController<ComponentActivity>.texts() = roots(get().window.decorView)
        .flatMap { it.semanticsOwner.getAllSemanticsNodes(mergingEnabled = true) }
        .flatMap { node -> node.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text } }

    private fun ActivityController<ComponentActivity>.showPage() {
        val soulseek = FfiDirectService("slskd", "Soulseek", false)
        get().setContent {
            SoulbeetTheme {
                DirectSearchPage(
                    direct = DirectSearchUi(isOpen = true, words = "static harbor", services = listOf(soulseek), isSettled = true),
                    shown = shown.value,
                    held = null,
                    offlineOnly = false,
                    isAdmin = false,
                    actions = DirectSearchActions({ searched += "search" }, {}, {}, {}, {}, {}),
                    pageEnd = 136.dp,
                    takesBack = true,
                    onBarHeight = {},
                )
            }
        }
        idle()
    }

    @Test
    fun aTurnedPhoneKeepsThePageAndAsksNobody() {
        val settings = InstrumentationRegistry.getInstrumentation().targetContext.contentResolver
        Settings.Global.putFloat(settings, Settings.Global.ANIMATOR_DURATION_SCALE, 0f)
        val of = SourcePickFor("direct 1", FfiPickTarget.Words("static harbor", FfiDirectScope.FOLDERS, emptyList()))
        val steps = mapOf(
            "before a search" to (null to "Search your sources directly"),
            "found" to (pickView(listOf(pickCard(songs = pickSongs(FfiPickSongState.TICKED), best = true))) to "Download (3)"),
            "nobody answered" to (pickView(emptyList()).copy(noAnswer = FfiPickNoAnswer.FAILED) to "Couldn’t reach the sources"),
        )
        for (text in listOf(1f, 2f)) for ((step, expected) in steps) {
            shown.value = expected.first?.let { SourcePickUi(of, it, FakeSourcePick()) }
            RuntimeEnvironment.setQualifiers(UPRIGHT)
            RuntimeEnvironment.setFontScale(text)
            val activity = Robolectric.buildActivity(ComponentActivity::class.java).setup()
            activity.showPage()
            for (way in listOf(ON_ITS_SIDE, UPRIGHT)) {
                RuntimeEnvironment.setQualifiers(way)
                RuntimeEnvironment.setFontScale(text)
                activity.recreate()
                activity.showPage()
                assertTrue("$step at $text, $way: ${activity.texts()}", expected.second in activity.texts())
            }
            activity.pause().stop().destroy()
        }
        assertEquals(emptyList<String>(), searched)
    }

    private companion object {
        const val UPRIGHT = "en-w390dp-h844dp-port-xhdpi"
        const val ON_ITS_SIDE = "en-w844dp-h390dp-land-xhdpi"
    }
}
