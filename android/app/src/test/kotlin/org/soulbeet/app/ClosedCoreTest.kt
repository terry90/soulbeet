package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.NoPointer
import org.soulbeet.core.SoulbeetCoreHandle
import org.soulbeet.corebindings.UniFFiCoreClient

/** Something may still hold the library of an account that has just signed out. */
class ClosedCoreTest {
    @Test
    fun aClosedLibraryAnswersWhatIsAskedOfItInPassing() {
        val core = UniFFiCoreClient(SoulbeetCoreHandle(NoPointer)).apply { close() }
        assertTrue("nothing is asked of a server for it", core.isOfflineOnly())
        core.setOfflineOnly(false)
        core.setActiveLocale("fr")
        assertEquals("en", core.getActiveLocale())
        assertNull(core.getLocalePreference())
        assertNull(core.oneStarDeletion())
        core.setLibraryImportsListener(null)
    }
}
