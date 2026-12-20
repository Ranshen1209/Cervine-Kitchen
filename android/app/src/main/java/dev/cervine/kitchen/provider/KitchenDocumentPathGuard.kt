package dev.cervine.kitchen.provider

import java.io.File
import java.io.FileNotFoundException
import java.nio.file.Files

/**
 * Pure JVM-testable path confinement guard for [KitchenDocumentsProvider].
 *
 * Document IDs follow the canonical scheme:
 * - Workspace root: `"work:"`
 * - Descendant: `"work:<relative/posix/path>"`
 *
 * Every resolution verifies lexical validity, blocks path traversal (`..`, `\`, NUL, leading `/`),
 * rejects sibling-prefix spoofing (`work_evil/`), and blocks symlink escapes outside `workRoot`.
 */
object KitchenDocumentPathGuard {
    const val ROOT_ID = "cervine_kitchen_work"
    const val ROOT_DOC_ID = "work:"

    fun isRoot(documentId: String): Boolean = documentId == ROOT_DOC_ID

    fun parentDocId(documentId: String): String? {
        val segments = runCatching { parseDocumentIdSegments(documentId) }.getOrNull() ?: return null
        if (segments.isEmpty()) return null
        if (segments.size == 1) return ROOT_DOC_ID
        return ROOT_DOC_ID + segments.dropLast(1).joinToString("/")
    }

    fun docIdForFile(workRoot: File, target: File): String {
        val rootCanonical = workRoot.canonicalFile
        verifyNoSymlinkEscape(rootCanonical, target)
        val targetCanonical = target.canonicalFile
        if (!isWithinRoot(rootCanonical, targetCanonical)) {
            throw SecurityException("Path escapes workspace root: ${target.path}")
        }
        if (targetCanonical == rootCanonical && !Files.isSymbolicLink(target.toPath())) {
            return ROOT_DOC_ID
        }
        // Keep the entry's own name even when it links to another file in this workspace.
        val parent = target.absoluteFile.parentFile?.canonicalFile
            ?: throw SecurityException("Invalid document parent")
        val entry = File(parent, target.name)
        val rel = entry.relativeTo(rootCanonical).path.replace(File.separatorChar, '/')
        return encodeExistingRelativePath(rel)
    }

    internal fun encodeExistingRelativePath(rel: String): String {
        validateRelativeSegments(rel)
        return ROOT_DOC_ID + rel
    }

    @Throws(SecurityException::class, FileNotFoundException::class)
    fun resolveExisting(workRoot: File, documentId: String): File {
        val rootCanonical = workRoot.canonicalFile
        val segments = parseDocumentIdSegments(documentId)
        if (segments.isEmpty()) {
            if (!rootCanonical.exists()) {
                throw FileNotFoundException("Workspace root does not exist: ${rootCanonical.path}")
            }
            return rootCanonical
        }

        val candidate = walkAndVerifySegments(rootCanonical, segments, documentId)
        val candidateCanonical = candidate.canonicalFile
        if (!isWithinRoot(rootCanonical, candidateCanonical)) {
            throw SecurityException("Resolved path escapes workspace root: $documentId")
        }
        if (!candidateCanonical.exists()) {
            throw FileNotFoundException("Document does not exist: $documentId")
        }
        return candidateCanonical
    }

    @Throws(SecurityException::class, FileNotFoundException::class)
    fun resolveChildForCreate(
        workRoot: File,
        parentDocumentId: String,
        rawDisplayName: String,
    ): File {
        val rootCanonical = workRoot.canonicalFile
        val parent = resolveExisting(rootCanonical, parentDocumentId)
        if (!parent.isDirectory) {
            throw FileNotFoundException("Parent document is not a directory: $parentDocumentId")
        }
        val parentCanonical = parent.canonicalFile
        if (!isWithinRoot(rootCanonical, parentCanonical)) {
            throw SecurityException("Parent escapes workspace root: $parentDocumentId")
        }
        val cleanName = validateChildName(rawDisplayName)
        val child = File(parentCanonical, cleanName)
        verifyNoSymlinkEscape(rootCanonical, child)
        val childParentCanonical = child.parentFile?.canonicalFile
            ?: throw SecurityException("Invalid child parent for $cleanName")
        if (childParentCanonical != parentCanonical || !isWithinRoot(rootCanonical, childParentCanonical)) {
            throw SecurityException("Child parent escapes workspace root: $cleanName")
        }
        val childCanonical = child.canonicalFile
        if (!isWithinRoot(rootCanonical, childCanonical) || childCanonical == rootCanonical) {
            throw SecurityException("Child path escapes workspace root: $cleanName")
        }
        return child
    }

    @Throws(SecurityException::class, FileNotFoundException::class)
    fun resolveUniqueChildForCreate(
        workRoot: File,
        parentDocumentId: String,
        rawDisplayName: String,
    ): File {
        val base = resolveChildForCreate(workRoot, parentDocumentId, rawDisplayName)
        if (!base.exists() && !Files.isSymbolicLink(base.toPath())) {
            return base
        }
        val baseName = base.name
        val dotIndex = baseName.lastIndexOf('.')
        val hasExt = dotIndex in 1 until baseName.length - 1
        val stem = if (hasExt) baseName.substring(0, dotIndex) else baseName
        val ext = if (hasExt) baseName.substring(dotIndex) else ""

        for (index in 1..9999) {
            val candidateName = "$stem ($index)$ext"
            val candidate = resolveChildForCreate(workRoot, parentDocumentId, candidateName)
            if (!candidate.exists() && !Files.isSymbolicLink(candidate.toPath())) {
                return candidate
            }
        }
        throw FileNotFoundException("Unable to allocate unique document name for $baseName")
    }

    fun validateChildName(rawDisplayName: String): String {
        if (rawDisplayName.indexOf('\u0000') >= 0) {
            throw SecurityException("Child name must not contain NUL byte")
        }
        val trimmed = rawDisplayName.trim()
        if (trimmed.isEmpty() ||
            trimmed == "." ||
            trimmed == ".." ||
            trimmed.contains('/') ||
            trimmed.contains('\\')
        ) {
            throw SecurityException("Invalid child document name: $rawDisplayName")
        }
        return trimmed
    }

    @Throws(SecurityException::class, FileNotFoundException::class)
    fun resolveForRename(
        workRoot: File,
        documentId: String,
        newDisplayName: String,
    ): Pair<File, File> {
        if (isRoot(documentId)) {
            throw SecurityException("Workspace root cannot be renamed")
        }
        val rootCanonical = workRoot.canonicalFile
        val segments = parseDocumentIdSegments(documentId)
        val entry = walkAndVerifySegments(rootCanonical, segments, documentId)
        if (!entry.exists()) throw FileNotFoundException("Document does not exist: $documentId")
        val parentCanonical = entry.parentFile?.canonicalFile
            ?: throw SecurityException("Invalid parent for $documentId")
        if (!isWithinRoot(rootCanonical, parentCanonical)) {
            throw SecurityException("Parent escapes workspace root: $documentId")
        }
        val source = File(parentCanonical, entry.name)
        val cleanName = validateChildName(newDisplayName)
        val target = File(parentCanonical, cleanName)
        verifyNoSymlinkEscape(rootCanonical, target)
        val targetCanonical = target.canonicalFile
        if (!isWithinRoot(rootCanonical, targetCanonical) || targetCanonical == rootCanonical) {
            throw SecurityException("Rename target escapes workspace root: $cleanName")
        }
        return source to target
    }

    @Throws(SecurityException::class, FileNotFoundException::class)
    fun deleteWithinRoot(workRoot: File, documentId: String) {
        if (isRoot(documentId)) {
            throw SecurityException("Workspace root cannot be deleted")
        }
        val rootCanonical = workRoot.canonicalFile
        val segments = parseDocumentIdSegments(documentId)
        val target = walkAndVerifySegments(rootCanonical, segments, documentId)
        val targetPath = target.toPath()
        if (!target.exists() && !Files.isSymbolicLink(targetPath)) {
            throw FileNotFoundException("Document does not exist: $documentId")
        }
        deleteTreeSafely(rootCanonical, target)
    }

    fun isChildDocument(
        workRoot: File,
        parentDocumentId: String,
        childDocumentId: String,
    ): Boolean {
        return runCatching {
            val rootCanonical = workRoot.canonicalFile
            val parentSegments = parseDocumentIdSegments(parentDocumentId)
            val childSegments = parseDocumentIdSegments(childDocumentId)

            val parentFile = if (parentSegments.isEmpty()) {
                rootCanonical
            } else {
                walkAndVerifySegments(rootCanonical, parentSegments, parentDocumentId)
            }
            val childFile = if (childSegments.isEmpty()) {
                rootCanonical
            } else {
                walkAndVerifySegments(rootCanonical, childSegments, childDocumentId)
            }

            val parentCanonical = parentFile.canonicalFile
            val childCanonical = childFile.canonicalFile
            if (!isWithinRoot(rootCanonical, parentCanonical) || !isWithinRoot(rootCanonical, childCanonical)) {
                return@runCatching false
            }
            if (parentCanonical.exists() && !parentCanonical.isDirectory) {
                return@runCatching false
            }
            childCanonical != parentCanonical && isWithinRoot(parentCanonical, childCanonical)
        }.getOrDefault(false)
    }

    /**
     * Validates a direct child discovered during directory listing and returns its document ID,
     * or `null` if the child is a broken symlink or escapes [workRoot].
     */
    fun resolveDirectChildDocIdIfSafe(
        workRoot: File,
        parentDocumentId: String,
        child: File,
    ): String? {
        return runCatching {
            val rootCanonical = workRoot.canonicalFile
            val childName = validateRelativeSegments(child.name).single()
            verifyNoSymlinkEscape(rootCanonical, child)
            val childCanonical = child.canonicalFile
            if (!isWithinRoot(rootCanonical, childCanonical) || !childCanonical.exists()) {
                return@runCatching null
            }
            val parentSegments = parseDocumentIdSegments(parentDocumentId)
            val fullSegments = parentSegments + childName
            encodeExistingRelativePath(fullSegments.joinToString("/"))
        }.getOrNull()
    }

    private fun deleteTreeSafely(rootCanonical: File, target: File) {
        val path = target.toPath()
        if (Files.isSymbolicLink(path)) {
            // Unlink the symlink itself without recursing into its target.
            Files.deleteIfExists(path)
            return
        }
        val canonical = target.canonicalFile
        if (!isWithinRoot(rootCanonical, canonical) || canonical == rootCanonical) {
            throw SecurityException("Refusing to delete path outside workspace root: ${target.path}")
        }
        if (canonical.isDirectory) {
            val children = canonical.listFiles().orEmpty()
            for (child in children) {
                deleteTreeSafely(rootCanonical, child)
            }
        }
        if (canonical.exists() && !canonical.delete()) {
            throw FileNotFoundException("Failed to delete document: ${canonical.name}")
        }
    }

    private fun parseDocumentIdSegments(documentId: String): List<String> {
        if (!documentId.startsWith(ROOT_DOC_ID)) {
            throw SecurityException("Invalid document ID prefix: $documentId")
        }
        val rel = documentId.removePrefix(ROOT_DOC_ID)
        if (rel.isEmpty()) {
            return emptyList()
        }
        return validateRelativeSegments(rel)
    }

    private fun validateRelativeSegments(rel: String): List<String> {
        if (rel.indexOf('\u0000') >= 0) {
            throw SecurityException("Document ID must not contain NUL byte")
        }
        if (rel.contains('\\')) {
            throw SecurityException("Document ID must not contain backslashes: $rel")
        }
        if (rel.startsWith('/') || rel.endsWith('/') || rel.contains("//")) {
            throw SecurityException("Malformed relative document path: $rel")
        }
        val segments = rel.split('/')
        for (segment in segments) {
            if (segment.isEmpty() || segment == "." || segment == "..") {
                throw SecurityException("Forbidden path segment in document ID: $rel")
            }
        }
        return segments
    }

    private fun walkAndVerifySegments(
        rootCanonical: File,
        segments: List<String>,
        documentId: String,
    ): File {
        var current = rootCanonical
        for (segment in segments) {
            val next = File(current, segment)
            verifyNoSymlinkEscape(rootCanonical, next)
            val nextCanonical = next.canonicalFile
            if (!isWithinRoot(rootCanonical, nextCanonical)) {
                throw SecurityException("Path traversal detected: $documentId")
            }
            current = next
        }
        return current
    }

    private fun verifyNoSymlinkEscape(rootCanonical: File, target: File) {
        val path = target.toPath()
        if (!Files.isSymbolicLink(path)) {
            return
        }
        val linkTarget = runCatching { Files.readSymbolicLink(path) }.getOrNull()
            ?: throw SecurityException("Unable to inspect symlink target: ${target.path}")
        val resolved = if (linkTarget.isAbsolute) {
            linkTarget.normalize()
        } else {
            val parentPath = path.parent ?: rootCanonical.toPath()
            parentPath.resolve(linkTarget).normalize()
        }
        val resolvedCanonical = resolved.toFile().canonicalFile
        if (!isWithinRoot(rootCanonical, resolvedCanonical)) {
            throw SecurityException("Symlink escapes workspace root: ${target.path}")
        }
    }

    private fun isWithinRoot(rootCanonical: File, candidateCanonical: File): Boolean {
        if (candidateCanonical == rootCanonical) return true
        val rootPrefix = if (rootCanonical.path.endsWith(File.separatorChar)) {
            rootCanonical.path
        } else {
            rootCanonical.path + File.separatorChar
        }
        return candidateCanonical.path.startsWith(rootPrefix)
    }
}
