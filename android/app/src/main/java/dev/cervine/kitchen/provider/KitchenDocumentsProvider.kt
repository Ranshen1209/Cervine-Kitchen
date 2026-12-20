package dev.cervine.kitchen.provider

import android.database.Cursor
import android.database.MatrixCursor
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.provider.DocumentsContract.Root
import android.provider.DocumentsProvider
import android.webkit.MimeTypeMap
import dev.cervine.kitchen.R
import java.io.File
import java.io.FileNotFoundException
import java.nio.file.Files
import java.util.Locale

/**
 * Exposes Cervine Kitchen's private workspace (`filesDir/work`) through Android SAF so
 * system Files and third-party file managers (e.g. MT Manager) can browse, edit, copy,
 * and manage unpacked ROM files directly without root.
 */
class KitchenDocumentsProvider : DocumentsProvider() {

    override fun onCreate(): Boolean {
        context?.let { ctx ->
            val workDir = File(ctx.filesDir, WORK_DIR_NAME)
            if (!workDir.exists()) {
                workDir.mkdirs()
            }
        }
        return true
    }

    override fun queryRoots(projection: Array<out String>?): Cursor {
        val cursor = MatrixCursor(projection ?: DEFAULT_ROOT_PROJECTION)
        val rootDir = workRoot()
        val ctx = context
        val title = ctx?.getString(R.string.app_name) ?: "Cervine Kitchen"
        val flags = Root.FLAG_SUPPORTS_CREATE or
            Root.FLAG_LOCAL_ONLY or
            Root.FLAG_SUPPORTS_IS_CHILD

        cursor.newRow().apply {
            add(Root.COLUMN_ROOT_ID, KitchenDocumentPathGuard.ROOT_ID)
            add(Root.COLUMN_FLAGS, flags)
            add(Root.COLUMN_ICON, R.mipmap.ic_launcher)
            add(Root.COLUMN_TITLE, title)
            add(Root.COLUMN_SUMMARY, WORKSPACE_SUMMARY)
            add(Root.COLUMN_DOCUMENT_ID, KitchenDocumentPathGuard.ROOT_DOC_ID)
            add(Root.COLUMN_AVAILABLE_BYTES, rootDir.usableSpace)
        }
        return cursor
    }

    override fun queryDocument(documentId: String, projection: Array<out String>?): Cursor {
        val cursor = MatrixCursor(projection ?: DEFAULT_DOCUMENT_PROJECTION)
        val rootDir = workRoot()
        val file = KitchenDocumentPathGuard.resolveExisting(rootDir, documentId)
        includeFile(cursor, documentId, file)
        return cursor
    }

    override fun queryChildDocuments(
        parentDocumentId: String,
        projection: Array<out String>?,
        sortOrder: String?,
    ): Cursor {
        val cursor = MatrixCursor(projection ?: DEFAULT_DOCUMENT_PROJECTION)
        val rootDir = workRoot()
        val parent = KitchenDocumentPathGuard.resolveExisting(rootDir, parentDocumentId)
        if (!parent.isDirectory) {
            throw FileNotFoundException("Not a directory: $parentDocumentId")
        }

        val children = parent.listFiles()
            .orEmpty()
            .mapNotNull { child ->
                val childDocId = KitchenDocumentPathGuard.resolveDirectChildDocIdIfSafe(
                    workRoot = rootDir,
                    parentDocumentId = parentDocumentId,
                    child = child,
                ) ?: return@mapNotNull null
                childDocId to child
            }
            .sortedWith(
                compareBy<Pair<String, File>>(
                    { !it.second.isDirectory },
                    { it.second.name.lowercase(Locale.ROOT) },
                ),
            )

        for ((childDocId, child) in children) {
            includeFile(cursor, childDocId, child)
        }

        context?.contentResolver?.let { cr ->
            val notifyUri = DocumentsContract.buildChildDocumentsUri(authority(), parentDocumentId)
            cursor.setNotificationUri(cr, notifyUri)
        }
        return cursor
    }

    override fun openDocument(
        documentId: String,
        mode: String,
        signal: CancellationSignal?,
    ): ParcelFileDescriptor {
        val rootDir = workRoot()
        val file = KitchenDocumentPathGuard.resolveExisting(rootDir, documentId)
        if (file.isDirectory) {
            throw FileNotFoundException("Cannot open directory: $documentId")
        }
        val accessMode = ParcelFileDescriptor.parseMode(mode)
        return ParcelFileDescriptor.open(file, accessMode)
    }

    override fun createDocument(
        parentDocumentId: String,
        mimeType: String,
        displayName: String,
    ): String {
        val rootDir = workRoot()
        val target = KitchenDocumentPathGuard.resolveUniqueChildForCreate(
            workRoot = rootDir,
            parentDocumentId = parentDocumentId,
            rawDisplayName = displayName,
        )
        val created = if (Document.MIME_TYPE_DIR == mimeType) {
            target.mkdir()
        } else {
            target.createNewFile()
        }
        if (!created) {
            throw FileNotFoundException("Failed to create document: ${target.name}")
        }
        notifyChildrenChanged(parentDocumentId)
        return KitchenDocumentPathGuard.docIdForFile(rootDir, target)
    }

    override fun deleteDocument(documentId: String) {
        val rootDir = workRoot()
        val parentDocId = KitchenDocumentPathGuard.parentDocId(documentId)
        KitchenDocumentPathGuard.deleteWithinRoot(rootDir, documentId)
        notifyChildrenChanged(parentDocId)
    }

    override fun renameDocument(documentId: String, displayName: String): String {
        val rootDir = workRoot()
        val parentDocId = KitchenDocumentPathGuard.parentDocId(documentId)
        val (source, target) = KitchenDocumentPathGuard.resolveForRename(
            workRoot = rootDir,
            documentId = documentId,
            newDisplayName = displayName,
        )
        if (target == source) {
            return KitchenDocumentPathGuard.docIdForFile(rootDir, source)
        }
        if (target.exists() || Files.isSymbolicLink(target.toPath())) {
            throw FileNotFoundException("Target document already exists: ${target.name}")
        }
        if (!source.renameTo(target)) {
            throw FileNotFoundException("Failed to rename ${source.name} to ${target.name}")
        }
        notifyChildrenChanged(parentDocId)
        return KitchenDocumentPathGuard.docIdForFile(rootDir, target)
    }

    override fun isChildDocument(parentDocumentId: String, documentId: String): Boolean {
        return KitchenDocumentPathGuard.isChildDocument(workRoot(), parentDocumentId, documentId)
    }

    private fun includeFile(cursor: MatrixCursor, documentId: String, file: File) {
        val isDir = file.isDirectory
        val isRoot = KitchenDocumentPathGuard.isRoot(documentId)
        val displayName = if (isRoot) WORKSPACE_SUMMARY else documentId.removePrefix(KitchenDocumentPathGuard.ROOT_DOC_ID).substringAfterLast('/')
        val mimeType = if (isDir) Document.MIME_TYPE_DIR else resolveMimeType(file)
        val flags = if (isDir) {
            var dirFlags = Document.FLAG_DIR_SUPPORTS_CREATE
            if (!isRoot) {
                dirFlags = dirFlags or Document.FLAG_SUPPORTS_DELETE or Document.FLAG_SUPPORTS_RENAME
            }
            dirFlags
        } else {
            Document.FLAG_SUPPORTS_WRITE or
                Document.FLAG_SUPPORTS_DELETE or
                Document.FLAG_SUPPORTS_RENAME
        }
        val size = if (isDir) 0L else file.length()

        cursor.newRow().apply {
            add(Document.COLUMN_DOCUMENT_ID, documentId)
            add(Document.COLUMN_DISPLAY_NAME, displayName)
            add(Document.COLUMN_MIME_TYPE, mimeType)
            add(Document.COLUMN_SIZE, size)
            add(Document.COLUMN_LAST_MODIFIED, file.lastModified())
            add(Document.COLUMN_FLAGS, flags)
        }
    }

    private fun resolveMimeType(file: File): String {
        val ext = file.extension.lowercase(Locale.ROOT)
        if (ext.isNotEmpty()) {
            MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)?.let { return it }
            if (ext in ROM_TEXT_EXTENSIONS) {
                return "text/plain"
            }
        }
        return "application/octet-stream"
    }

    private fun workRoot(): File {
        val ctx = context ?: throw IllegalStateException("DocumentsProvider context unavailable")
        val dir = File(ctx.filesDir, WORK_DIR_NAME)
        if (!dir.exists()) {
            dir.mkdirs()
        }
        return dir
    }

    private fun authority(): String {
        val pkg = context?.packageName ?: "dev.cervine.kitchen"
        return "$pkg.documents"
    }

    private fun notifyChildrenChanged(parentDocId: String?) {
        if (parentDocId.isNullOrEmpty()) return
        val cr = context?.contentResolver ?: return
        val uri = DocumentsContract.buildChildDocumentsUri(authority(), parentDocId)
        cr.notifyChange(uri, null)
    }

    companion object {
        private const val WORK_DIR_NAME = "work"
        private const val WORKSPACE_SUMMARY = "ROM 工作区"

        private val ROM_TEXT_EXTENSIONS = setOf(
            "prop",
            "rc",
            "te",
            "cil",
            "fstab",
            "conf",
            "cfg",
            "ini",
            "sh",
            "contexts",
        )

        private val DEFAULT_ROOT_PROJECTION = arrayOf(
            Root.COLUMN_ROOT_ID,
            Root.COLUMN_FLAGS,
            Root.COLUMN_ICON,
            Root.COLUMN_TITLE,
            Root.COLUMN_SUMMARY,
            Root.COLUMN_DOCUMENT_ID,
            Root.COLUMN_AVAILABLE_BYTES,
        )

        private val DEFAULT_DOCUMENT_PROJECTION = arrayOf(
            Document.COLUMN_DOCUMENT_ID,
            Document.COLUMN_MIME_TYPE,
            Document.COLUMN_DISPLAY_NAME,
            Document.COLUMN_LAST_MODIFIED,
            Document.COLUMN_FLAGS,
            Document.COLUMN_SIZE,
        )
    }
}
