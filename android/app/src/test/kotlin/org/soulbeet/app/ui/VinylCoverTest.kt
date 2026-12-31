package org.soulbeet.app.ui

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Color
import android.os.Looper
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertHeightIsEqualTo
import androidx.compose.ui.test.assertWidthIsEqualTo
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import coil.Coil
import coil.ImageLoader
import coil.request.ErrorResult
import coil.request.ImageRequest
import coil.request.SuccessResult
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.CatalogCover
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.catalogAlbum
import org.soulbeet.app.catalogSong
import org.soulbeet.app.cover
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.CoverLoading
import org.soulbeet.app.ui.components.LocalCoverLoading
import org.soulbeet.app.ui.components.VinylCover
import org.soulbeet.app.withCatalogCovers
import org.soulbeet.corebindings.CoreClient
import java.io.ByteArrayOutputStream
import java.io.IOException

/** SOULBEET_SCREENSHOT_DIR saves the record and what comes over it. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], application = Application::class, qualifiers = "en-w390dp-h844dp-xhdpi")
class VinylCoverTest {
    @get:Rule val compose = createComposeRule()

    private class Ask(val release: String) {
        val answer = CompletableDeferred<ByteArray?>()
        var isLetGo = false
    }

    private val asks = mutableListOf<Ask>()
    private val core: CoreClient = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        override suspend fun catalogCover(releaseMbid: String, releaseGroupMbid: String?): ByteArray? {
            val ask = Ask(releaseMbid).also(asks::add)
            return try {
                ask.answer.await()
            } finally {
                ask.isLetGo = !ask.answer.isCompleted
            }
        }
    }
    private val app = ApplicationProvider.getApplicationContext<Application>()
    private lateinit var loader: ImageLoader
    private var loading by mutableStateOf(CoverLoading(keepsCovers = true))
    private val red = picture(Color.RED)

    private fun picture(color: Int): ByteArray = ByteArrayOutputStream().also {
        val bitmap = Bitmap.createBitmap(120, 120, Bitmap.Config.ARGB_8888).apply { eraseColor(color) }
        bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)
    }.toByteArray()

    @Before
    fun setUp() {
        loader = ImageLoader.Builder(app).withCatalogCovers { core }.dispatcher(Dispatchers.Main.immediate).build()
        Coil.setImageLoader(loader)
    }

    @After
    fun tearDown() = Coil.reset()

    private fun show(content: @Composable () -> Unit) = compose.setContent {
        SoulbeetTheme {
            CompositionLocalProvider(LocalCoverLoading provides loading) {
                Column(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas).padding(16.dp)) { content() }
            }
        }
    }

    @Composable
    private fun Cover(cover: Any?) = VinylCover(cover, 44.dp, SoulbeetShapes.sm, Modifier.testTag("cover"))

    /** What is drawn at the label of the record. */
    private fun middle(): Int {
        val box = compose.onNodeWithTag("cover").getUnclippedBoundsInRoot()
        return with(compose.density) {
            compose.drawScreen().getPixel(((box.left + box.right) / 2).roundToPx() + 6, ((box.top + box.bottom) / 2).roundToPx())
        }
    }

    private val isRed get() = middle() == Color.RED

    @Test
    fun aKeptCoverIsAskedOfTheServerAndAnyOtherComesFromItsAddress() {
        val url = "https://covers.invalid/7.jpg"
        val song = catalogSong("Tidal Memory").copy(coverUrl = url, releaseMbid = "R-1", releaseGroupMbid = "g")
        assertEquals(CatalogCover("r-1", "g"), song.cover(keepsCovers = true))
        assertEquals("an older server has none", url, song.cover(keepsCovers = false))
        assertEquals(url, song.copy(releaseMbid = null).cover(keepsCovers = true))
        val album = catalogAlbum("Driftwood Codes").copy(id = "r-2")
        assertEquals(CatalogCover("r-2", null), album.cover(keepsCovers = true))
        assertEquals("another catalog has other ids", null, album.copy(provider = "deezer").cover(keepsCovers = true))
    }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    private fun ask(release: String, answer: Ask.() -> Unit) = runBlocking {
        val before = asks.size
        val request = loader.enqueue(ImageRequest.Builder(app).data(CatalogCover(release, null)).size(88).build())
        idle()
        asks.drop(before).forEach(answer)
        idle()
        request.job.await()
    }

    @Test
    fun aMissingCoverIsAskedForOnceAndAFaultAgain() {
        repeat(2) { assertTrue(ask("bare") { answer.complete(null) } is ErrorResult) }
        assertEquals("nobody asks again for what is not there", 1, asks.size)
        assertTrue(ask("busy") { answer.completeExceptionally(IOException("away")) } is ErrorResult)
        assertTrue("a fault is no answer", ask("busy") { answer.complete(red) } is SuccessResult)
        assertTrue(ask("busy") { answer.complete(red) } is SuccessResult)
        assertEquals("the picture stays in memory", listOf("bare", "busy", "busy"), asks.map { it.release })
    }

    @Test
    fun theRecordIsThereAtOnceAndTheCoverComesSoftlyOverIt() {
        compose.mainClock.autoAdvance = false
        show { Cover(CatalogCover("one", null)) }
        compose.mainClock.advanceTimeBy(32)
        val record = middle()
        assertNotEquals(Color.RED, record)
        asks.single().answer.complete(red)
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(200)
        val between = middle()
        assertTrue("half way it is neither", between != record && !isRed)
        compose.mainClock.advanceTimeBy(500)
        assertTrue(isRed)
        compose.onNodeWithTag("cover").assertWidthIsEqualTo(44.dp).assertHeightIsEqualTo(44.dp)
    }

    @Test
    fun aCoverThatWasSeenIsThereWithoutWaiting() {
        ask("one") { answer.complete(red) }
        compose.mainClock.autoAdvance = false
        show { Cover(CatalogCover("one", null)) }
        repeat(2) { compose.mainClock.advanceTimeByFrame() }
        assertTrue(isRed)
        assertEquals(1, asks.size)
    }

    @Test
    fun aRowThatIsUsedAgainNeverShowsThePictureOfAnother() {
        var cover by mutableStateOf(CatalogCover("one", null))
        show { Cover(cover) }
        compose.waitForIdle()
        cover = CatalogCover("two", null)
        compose.waitForIdle()
        assertTrue("nobody waits for the first one any more", asks[0].isLetGo)
        asks[1].answer.complete(red)
        compose.waitForIdle()
        assertTrue(isRed)
        cover = CatalogCover("three", null)
        compose.waitForIdle()
        assertTrue("the last picture is gone with its row", !isRed)
    }

    @Test
    fun theLightMovesOnlyWhileACoverIsLoadedAndTheListenerLikesMotion() {
        fun moves(): Boolean {
            val seen = (1..6).map {
                compose.mainClock.advanceTimeBy(300)
                compose.onNodeWithTag("cover").getUnclippedBoundsInRoot().let { box ->
                    val screen = compose.drawScreen()
                    with(compose.density) {
                        (box.left.roundToPx() until box.right.roundToPx()).map { screen.getPixel(it, box.top.roundToPx() + 20) }
                    }
                }
            }
            return seen.distinct().size > 1
        }
        compose.mainClock.autoAdvance = false
        show { Cover(CatalogCover("one", null)) }
        compose.mainClock.advanceTimeBy(32)
        assertTrue(moves())
        loading = loading.copy(moves = false)
        compose.mainClock.advanceTimeBy(32)
        assertEquals("the phone shows no motion", false, moves())
        loading = loading.copy(moves = true)
        asks.last().answer.complete(null)
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(32)
        assertEquals("there is no cover to wait for", false, moves())
    }

    @Test
    fun nothingIsAskedForWhileOfflineOnlyOrDataSaverIsOn() {
        loading = loading.copy(canAsk = false)
        show { Cover(CatalogCover("one", null)) }
        compose.waitForIdle()
        assertEquals(emptyList<Any>(), asks)
        loading = loading.copy(canAsk = true)
        compose.waitForIdle()
        assertEquals(1, asks.size)
    }

    @Test
    fun theRecordInEverySize() {
        val covers = listOf(null, CatalogCover("one", null), CatalogCover("two", null))
        compose.mainClock.autoAdvance = false
        show {
            LazyColumn {
                items(covers) { VinylCover(it, 44.dp, SoulbeetShapes.sm, Modifier.padding(bottom = 16.dp)) }
                items(covers) { VinylCover(it, 160.dp, SoulbeetShapes.md, Modifier.padding(bottom = 16.dp)) }
            }
        }
        compose.mainClock.advanceTimeBy(900)
        asks.filter { it.release == "two" }.forEach { it.answer.complete(red) }
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(200)
        compose.saveScreen("covers")
    }
}
