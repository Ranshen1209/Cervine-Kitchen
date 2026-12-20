package dev.cervine.kitchen.data

import java.util.concurrent.atomic.AtomicInteger
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SafStorageBridgeTest {

    @Test
    fun safReadableSourceCloseIsIdempotentAndRunsOnUseExit() {
        val closeCalls = AtomicInteger(0)
        val source = SafReadableSource(
            path = "/proc/self/fd/74",
            displayName = "miui_SONGYUAN_OS4.zip",
            isDirectFd = true,
        ) {
            closeCalls.incrementAndGet()
        }

        assertEquals("/proc/self/fd/74", source.path)
        assertEquals("miui_SONGYUAN_OS4.zip", source.displayName)
        assertTrue(source.isDirectFd)

        source.use {
            assertEquals(0, closeCalls.get())
        }
        assertEquals(1, closeCalls.get())

        // Repeated close calls must be a no-op so FD / staged cleanup never runs twice.
        source.close()
        source.close()
        assertEquals(1, closeCalls.get())
    }

    @Test
    fun safReadableSourceClosesCleanlyWhenBlockThrows() {
        val closeCalls = AtomicInteger(0)
        val source = SafReadableSource(
            path = "/cache/saf_stage/s_1/super.img",
            displayName = "super.img",
            isDirectFd = false,
        ) {
            closeCalls.incrementAndGet()
        }

        assertFalse(source.isDirectFd)
        val thrown = runCatching {
            source.use {
                throw IllegalStateException("simulated import failure")
            }
        }.exceptionOrNull()

        assertTrue(thrown is IllegalStateException)
        assertEquals(1, closeCalls.get())
    }

    @Test
    fun sanitizeFileNameStripsTraversalAndSpecialChars() {
        assertEquals("payload.bin", SafStorageBridge.sanitizeFileName("content://foo/bar/payload.bin"))
        assertEquals("super.img", SafStorageBridge.sanitizeFileName("..\\..\\super.img"))
        assertEquals("a_b.zip", SafStorageBridge.sanitizeFileName("a\u0000b.zip"))

        val fallback = SafStorageBridge.sanitizeFileName("..", fallbackPrefix = "rom")
        assertTrue(fallback.startsWith("rom_"))
        assertTrue(fallback.endsWith(".bin"))
    }
}
