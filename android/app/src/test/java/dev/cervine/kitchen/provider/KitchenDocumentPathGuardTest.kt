package dev.cervine.kitchen.provider

import java.io.File
import java.io.FileNotFoundException
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class KitchenDocumentPathGuardTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    private fun createWorkRoot(): File {
        return tempFolder.newFolder("work").canonicalFile
    }

    @Test
    fun rootResolutionAndNestedRoundtripSucceed() {
        val workRoot = createWorkRoot()
        val projectDir = File(workRoot, "songyuan_os4/system").apply { mkdirs() }
        val propFile = File(projectDir, "build.prop").apply { writeText("ro.product.device=songyuan\n") }

        assertTrue(KitchenDocumentPathGuard.isRoot(KitchenDocumentPathGuard.ROOT_DOC_ID))
        assertFalse(KitchenDocumentPathGuard.isRoot("work:songyuan_os4"))

        assertEquals(workRoot, KitchenDocumentPathGuard.resolveExisting(workRoot, KitchenDocumentPathGuard.ROOT_DOC_ID))
        assertEquals(KitchenDocumentPathGuard.ROOT_DOC_ID, KitchenDocumentPathGuard.docIdForFile(workRoot, workRoot))

        val dirDocId = KitchenDocumentPathGuard.docIdForFile(workRoot, projectDir)
        assertEquals("work:songyuan_os4/system", dirDocId)
        assertEquals(projectDir.canonicalFile, KitchenDocumentPathGuard.resolveExisting(workRoot, dirDocId))

        val fileDocId = KitchenDocumentPathGuard.docIdForFile(workRoot, propFile)
        assertEquals("work:songyuan_os4/system/build.prop", fileDocId)
        assertEquals(propFile.canonicalFile, KitchenDocumentPathGuard.resolveExisting(workRoot, fileDocId))
        assertEquals("work:songyuan_os4/system", KitchenDocumentPathGuard.parentDocId(fileDocId))
        assertEquals(KitchenDocumentPathGuard.ROOT_DOC_ID, KitchenDocumentPathGuard.parentDocId("work:songyuan_os4"))
        assertNull(KitchenDocumentPathGuard.parentDocId(KitchenDocumentPathGuard.ROOT_DOC_ID))
    }

    @Test
    fun existingNamesKeepLeadingAndTrailingSpaces() {
        val root = createWorkRoot()
        for (name in listOf("boot.img", " boot.img", "boot.img ", " boot.img ")) {
            val id = KitchenDocumentPathGuard.encodeExistingRelativePath(name)
            assertEquals("work:$name", id)
            assertEquals("work:", KitchenDocumentPathGuard.parentDocId(id))
            // Win32 rejects opening names ending in a space.
            if (File.separatorChar == '/' || !name.endsWith(' ')) {
                val file = File(root, name).apply { writeText(name) }
                assertEquals(id, KitchenDocumentPathGuard.resolveDirectChildDocIdIfSafe(root, "work:", file))
                assertEquals(file, KitchenDocumentPathGuard.resolveExisting(root, id))
                assertEquals(id, KitchenDocumentPathGuard.docIdForFile(root, file))
            }
        }
    }

    @Test
    fun renamingSymlinkPreservesItsTargetAndOwnDocumentId() {
        val root = createWorkRoot()
        val target = File(root, "original.img").apply { mkdir() }
        File(target, "data").writeText("keep")
        val link = File(root, "alias.img")
        try {
            Files.createSymbolicLink(link.toPath(), target.toPath())
        } catch (error: java.nio.file.FileSystemException) {
            if (File.separatorChar == '/') throw error
            // A Windows directory junction exercises the same rename without elevated privileges.
            val process = ProcessBuilder("cmd.exe", "/d", "/c", "mklink", "/J", "alias.img", "original.img")
                .directory(root).start()
            assertEquals(0, process.waitFor())
        }
        assertEquals("work:alias.img", KitchenDocumentPathGuard.docIdForFile(root, link))
        val (source, dest) = KitchenDocumentPathGuard.resolveForRename(root, "work:alias.img", "moved.img")
        assertEquals(link, source)
        assertTrue(source.renameTo(dest))
        assertTrue(Files.isSameFile(target.toPath(), dest.toPath()))
        assertEquals("work:moved.img", KitchenDocumentPathGuard.docIdForFile(root, dest))
        assertEquals("keep", File(dest, "data").readText())
        Files.delete(dest.toPath())
        assertEquals("keep", File(target, "data").readText())
    }

    @Test
    fun missingDocumentThrowsFileNotFoundException() {
        val workRoot = createWorkRoot()
        assertThrows<FileNotFoundException> {
            KitchenDocumentPathGuard.resolveExisting(workRoot, "work:does_not_exist.img")
        }
    }

    @Test
    fun traversalBackslashNullAndMalformedDocIdsAreRejected() {
        val workRoot = createWorkRoot()
        File(workRoot, "proj").mkdirs()

        val maliciousIds = listOf(
            "",
            "other:proj",
            "work:..",
            "work:.",
            "work:../config",
            "work:proj/../../secret",
            "work:proj/./file",
            "work:..\\secret",
            "work:proj\\file",
            "work:/etc/passwd",
            "work:proj/",
            "work:proj//nested",
            "work:proj/file\u0000.img",
        )

        for (badId in maliciousIds) {
            assertThrows<SecurityException>("Expected SecurityException for docId=$badId") {
                KitchenDocumentPathGuard.resolveExisting(workRoot, badId)
            }
        }
    }

    @Test
    fun siblingPrefixSpoofingIsRejected() {
        val workRoot = createWorkRoot()
        val siblingEvil = File(workRoot.parentFile, "work_evil").apply { mkdirs() }
        val secretFile = File(siblingEvil, "secret.txt").apply { writeText("secret") }

        assertThrows<SecurityException> {
            KitchenDocumentPathGuard.docIdForFile(workRoot, siblingEvil)
        }
        assertThrows<SecurityException> {
            KitchenDocumentPathGuard.docIdForFile(workRoot, secretFile)
        }
    }

    @Test
    fun symlinkEscapeOutsideWorkRootIsRejected() {
        val workRoot = createWorkRoot()
        val outsideDir = tempFolder.newFolder("outside").canonicalFile
        val outsideSecret = File(outsideDir, "token.txt").apply { writeText("top-secret") }
        val linkFile = File(workRoot, "escape_link")

        val symlinkCreated = try {
            Files.createSymbolicLink(linkFile.toPath(), outsideSecret.toPath())
            true
        } catch (_: Throwable) {
            // Windows without Developer Mode / SeCreateSymbolicLinkPrivilege denies symlink creation.
            false
        }
        if (!symlinkCreated) {
            return
        }

        assertThrows<SecurityException> {
            KitchenDocumentPathGuard.resolveExisting(workRoot, "work:escape_link")
        }
        assertThrows<SecurityException> {
            KitchenDocumentPathGuard.docIdForFile(workRoot, linkFile)
        }
        assertNull(
            KitchenDocumentPathGuard.resolveDirectChildDocIdIfSafe(
                workRoot = workRoot,
                parentDocumentId = KitchenDocumentPathGuard.ROOT_DOC_ID,
                child = linkFile,
            ),
        )
        assertFalse(
            KitchenDocumentPathGuard.isChildDocument(
                workRoot = workRoot,
                parentDocumentId = KitchenDocumentPathGuard.ROOT_DOC_ID,
                childDocumentId = "work:escape_link",
            ),
        )
    }

    @Test
    fun deleteAndRenameOnRootAreRejected() {
        val workRoot = createWorkRoot()
        assertThrows<SecurityException> {
            KitchenDocumentPathGuard.deleteWithinRoot(workRoot, KitchenDocumentPathGuard.ROOT_DOC_ID)
        }
        assertThrows<SecurityException> {
            KitchenDocumentPathGuard.resolveForRename(workRoot, KitchenDocumentPathGuard.ROOT_DOC_ID, "renamed")
        }
    }

    @Test
    fun resolveChildForCreateValidatesChildNamesAndCollisionSuffixes() {
        val workRoot = createWorkRoot()
        val projDir = File(workRoot, "proj").apply { mkdirs() }

        val invalidNames = listOf("", "   ", ".", "..", "a/b", "a\\b", "bad\u0000name")
        for (badName in invalidNames) {
            assertThrows<SecurityException>("Expected SecurityException for childName=$badName") {
                KitchenDocumentPathGuard.resolveChildForCreate(workRoot, "work:proj", badName)
            }
        }

        val validTarget = KitchenDocumentPathGuard.resolveChildForCreate(workRoot, "work:proj", "notes.txt")
        assertEquals(File(projDir, "notes.txt").canonicalFile, validTarget.canonicalFile)
        validTarget.writeText("v1")

        val firstCollision = KitchenDocumentPathGuard.resolveUniqueChildForCreate(workRoot, "work:proj", "notes.txt")
        assertEquals("notes (1).txt", firstCollision.name)
        firstCollision.writeText("v2")

        val secondCollision = KitchenDocumentPathGuard.resolveUniqueChildForCreate(workRoot, "work:proj", "notes.txt")
        assertEquals("notes (2).txt", secondCollision.name)

        val folder = File(projDir, "out").apply { mkdirs() }
        assertTrue(folder.isDirectory)
        val folderCollision = KitchenDocumentPathGuard.resolveUniqueChildForCreate(workRoot, "work:proj", "out")
        assertEquals("out (1)", folderCollision.name)
    }

    @Test
    fun renameAndRecursiveDeleteWorkWithinRoot() {
        val workRoot = createWorkRoot()
        val projDir = File(workRoot, "proj").apply { mkdirs() }
        val file = File(projDir, "old.img").apply { writeText("img") }

        val (src, dst) = KitchenDocumentPathGuard.resolveForRename(workRoot, "work:proj/old.img", "new.img")
        assertEquals(file.canonicalFile, src)
        assertEquals(File(projDir, "new.img").canonicalFile, dst.canonicalFile)
        assertTrue(src.renameTo(dst))
        assertEquals("work:proj/new.img", KitchenDocumentPathGuard.docIdForFile(workRoot, dst))

        KitchenDocumentPathGuard.deleteWithinRoot(workRoot, "work:proj")
        assertFalse(projDir.exists())
        assertTrue(workRoot.exists())
    }

    @Test
    fun isChildDocumentHandlesHierarchyAndRejectsSpoofing() {
        val workRoot = createWorkRoot()
        File(workRoot, "proj/sub").mkdirs()
        File(workRoot, "proj/sub/a.img").writeText("a")
        File(workRoot, "proj_other").mkdirs()
        File(workRoot, "proj_other/b.img").writeText("b")

        assertTrue(KitchenDocumentPathGuard.isChildDocument(workRoot, "work:", "work:proj"))
        assertTrue(KitchenDocumentPathGuard.isChildDocument(workRoot, "work:", "work:proj/sub/a.img"))
        assertTrue(KitchenDocumentPathGuard.isChildDocument(workRoot, "work:proj", "work:proj/sub"))
        assertTrue(KitchenDocumentPathGuard.isChildDocument(workRoot, "work:proj", "work:proj/sub/a.img"))

        assertFalse(KitchenDocumentPathGuard.isChildDocument(workRoot, "work:proj", "work:proj"))
        assertFalse(KitchenDocumentPathGuard.isChildDocument(workRoot, "work:proj", "work:proj_other/b.img"))
        assertFalse(KitchenDocumentPathGuard.isChildDocument(workRoot, "work:proj/sub", "work:proj"))
        assertFalse(KitchenDocumentPathGuard.isChildDocument(workRoot, "work:proj/sub/a.img", "work:proj/sub/a.img/x"))
        assertFalse(KitchenDocumentPathGuard.isChildDocument(workRoot, "work:", "work:../outside"))
    }

    @Test
    fun documentsProviderIsRegisteredInManifestWithManageDocumentsPermission() {
        val manifestFile = listOf(
            File("src/main/AndroidManifest.xml"),
            File("app/src/main/AndroidManifest.xml"),
        ).firstOrNull { it.isFile }
            ?: throw AssertionError("Could not locate AndroidManifest.xml")

        val xml = manifestFile.readText(Charsets.UTF_8)
        val blockMatch = Regex(
            """<provider[^>]*android:name="\.provider\.KitchenDocumentsProvider"[\s\S]*?</provider>""",
        ).find(xml)
        assertTrue("KitchenDocumentsProvider must be declared in AndroidManifest.xml", blockMatch != null)
        val block = blockMatch!!.value
        assertTrue(block.contains("""android:authorities="${'$'}{applicationId}.documents""""))
        assertTrue(block.contains("""android:exported="true""""))
        assertTrue(block.contains("""android:grantUriPermissions="true""""))
        assertTrue(block.contains("""android:permission="android.permission.MANAGE_DOCUMENTS""""))
        assertTrue(block.contains("""android:name="android.content.action.DOCUMENTS_PROVIDER""""))
    }

    private inline fun <reified T : Throwable> assertThrows(
        message: String? = null,
        block: () -> Unit,
    ) {
        try {
            block()
        } catch (t: Throwable) {
            if (T::class.java.isInstance(t)) {
                return
            }
            fail("${message ?: "Unexpected exception"}: expected ${T::class.java.simpleName}, got ${t::class.java.simpleName}: ${t.message}")
        }
        fail(message ?: "Expected ${T::class.java.simpleName} to be thrown")
    }
}
