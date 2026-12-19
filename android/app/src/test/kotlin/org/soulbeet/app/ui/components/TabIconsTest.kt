package org.soulbeet.app.ui.components

import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.PathNode
import androidx.compose.ui.graphics.vector.VectorPath
import androidx.compose.ui.test.junit4.createComposeRule
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.AppTab

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class TabIconsTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun eachDestinationKeepsItsOwnGlyphAsSelectionChanges() {
        val selected = mutableStateOf<AppTab?>(null)
        val paths = mutableMapOf<AppTab, VectorPath>()
        compose.setContent {
            for (tab in AppTab.entries) {
                val path = tab.tabIcon(selected = tab == selected.value).root.single() as VectorPath
                SideEffect { paths[tab] = path }
            }
        }

        val outlines = compose.runOnIdle { paths.mapValues { it.value.pathData } }
        for (current in AppTab.entries) {
            compose.runOnIdle { selected.value = current }
            compose.runOnIdle {
                for (tab in AppTab.entries) {
                    val active = tab == current
                    val path = paths.getValue(tab)
                    val start = when (tab) {
                        AppTab.HOME -> PathNode.MoveTo(3.3f, 10.1f)
                        AppTab.DISCOVER -> PathNode.MoveTo(10f, 3f)
                        AppTab.SEARCH -> PathNode.MoveTo(2.7f, 10.6f)
                        AppTab.LIBRARY -> PathNode.MoveTo(3.4f, 3.3f)
                    }
                    val label = "$tab with $current selected"
                    assertEquals(label, start, path.pathData.first())
                    assertEquals(label, outlines.getValue(tab), path.pathData)
                    assertNull(label, path.fill)
                    assertNotNull(label, path.stroke)
                    assertEquals(label, if (active) 2.15f else 1.75f, path.strokeLineWidth, 0f)
                    assertEquals(label, StrokeCap.Round, path.strokeLineCap)
                    assertEquals(label, StrokeJoin.Round, path.strokeLineJoin)
                }
            }
        }
    }
}
