package dev.cervine.kitchen.data

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import android.system.Os
import android.system.OsConstants
import java.io.Closeable
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.util.UUID
import java.util.concurrent.CancellationException
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Closeable handle to a readable SAF document source, backed either by a zero-copy
 * `/proc/self/fd/<fd>` path or a staged cache file. [close] is idempotent.
 */
class SafReadableSource(
    val path: String,
    val displayName: String,
    val isDirectFd: Boolean,
    private val closeAction: () -> Unit,
) : Closeable {
    private val closed = AtomicBoolean(false)

    override fun close() {
        if (closed.compareAndSet(false, true)) {
            closeAction()
        }
    }
}

/**
 * Pure Kotlin SAF (Storage Access Framework) streaming bridge with zero root requirement.
 * Streams large ROM images / archives in 256 KiB chunks with per-chunk cancellation checks
 * and automatic partial-file cleanup on cancel or I/O error.
 */
object SafStorageBridge {
    private const val STREAM_BUFFER_BYTES = 256 * 1024
    private const val MAX_FILE_NAME_LENGTH = 160
    const val DEFAULT_STAGE_SUBDIR = "saf_stage"

    fun sanitizeFileName(raw: String?, fallbackPrefix: String = "import"): String {
        val candidate = raw
            ?.substringAfterLast('/')
            ?.substringAfterLast('\\')
            ?.replace('\u0000', '_')
            ?.replace(Regex("[\\r\\n\\t:*?\"<>|]"), "_")
            ?.trim()
            ?.trimStart('.')
            .orEmpty()

        if (candidate.isEmpty() || candidate == "." || candidate == "..") {
            return "${fallbackPrefix}_${System.currentTimeMillis()}.bin"
        }

        if (candidate.length <= MAX_FILE_NAME_LENGTH) {
            return candidate
        }

        val dotIndex = candidate.lastIndexOf('.')
        return if (dotIndex in 1 until candidate.length - 1) {
            val ext = candidate.substring(dotIndex).take(24)
            val stemMax = (MAX_FILE_NAME_LENGTH - ext.length).coerceAtLeast(16)
            candidate.substring(0, stemMax) + ext
        } else {
            candidate.take(MAX_FILE_NAME_LENGTH)
        }
    }

    fun queryDisplayName(context: Context, uri: Uri): String {
        val queried = runCatching {
            context.contentResolver.query(
                uri,
                arrayOf(OpenableColumns.DISPLAY_NAME),
                null,
                null,
                null,
            )?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0 && !cursor.isNull(idx)) cursor.getString(idx) else null
                } else {
                    null
                }
            }
        }.getOrNull()

        val fallback = queried ?: uri.lastPathSegment
            ?.substringAfterLast('/')
            ?.substringAfterLast(':')

        return sanitizeFileName(fallback)
    }

    fun queryFileSize(context: Context, uri: Uri): Long {
        val queried = runCatching {
            context.contentResolver.query(
                uri,
                arrayOf(OpenableColumns.SIZE),
                null,
                null,
                null,
            )?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val idx = cursor.getColumnIndex(OpenableColumns.SIZE)
                    if (idx >= 0 && !cursor.isNull(idx)) cursor.getLong(idx) else -1L
                } else {
                    -1L
                }
            }
        }.getOrNull()

        if (queried != null && queried >= 0L) {
            return queried
        }

        return runCatching {
            context.contentResolver.openAssetFileDescriptor(uri, "r")?.use { afd ->
                if (afd.length >= 0L) afd.length else -1L
            } ?: -1L
        }.getOrDefault(-1L)
    }

    @Throws(IOException::class, CancellationException::class)
    fun copyUriToFile(
        context: Context,
        uri: Uri,
        destFile: File,
        isCanceled: () -> Boolean = { false },
        onProgress: (copied: Long, total: Long) -> Unit = { _, _ -> },
    ): File {
        if (isCanceled()) {
            throw CancellationException("任务已取消")
        }
        destFile.parentFile?.let { parent ->
            if (!parent.exists() && !parent.mkdirs()) {
                throw IOException("无法创建目标目录: ${parent.absolutePath}")
            }
        }

        val total = queryFileSize(context, uri)
        val input = context.contentResolver.openInputStream(uri)
            ?: throw IOException("无法打开所选文档进行读取")

        var copied = 0L
        val buffer = ByteArray(STREAM_BUFFER_BYTES)
        try {
            input.use { src ->
                FileOutputStream(destFile).use { out ->
                    onProgress(0L, total)
                    while (true) {
                        if (isCanceled()) {
                            throw CancellationException("任务已取消")
                        }
                        val read = src.read(buffer)
                        if (read < 0) break
                        if (read == 0) continue
                        out.write(buffer, 0, read)
                        copied += read
                        onProgress(copied, total)
                    }
                    out.flush()
                }
            }
            if (isCanceled()) {
                throw CancellationException("任务已取消")
            }
            return destFile
        } catch (t: Throwable) {
            runCatching { destFile.delete() }
            throw t
        }
    }

    @Throws(IOException::class, CancellationException::class)
    fun copyFileToUri(
        context: Context,
        srcFile: File,
        destUri: Uri,
        isCanceled: () -> Boolean = { false },
        onProgress: (copied: Long, total: Long) -> Unit = { _, _ -> },
    ): Long {
        if (isCanceled()) {
            throw CancellationException("任务已取消")
        }
        if (!srcFile.isFile || !srcFile.canRead()) {
            throw IOException("源文件不存在或无法读取: ${srcFile.name}")
        }
        val total = srcFile.length()
        val output = runCatching {
            context.contentResolver.openOutputStream(destUri, "w")
        }.getOrNull() ?: context.contentResolver.openOutputStream(destUri)
            ?: throw IOException("无法打开目标位置进行写入")

        var copied = 0L
        val buffer = ByteArray(STREAM_BUFFER_BYTES)
        FileInputStream(srcFile).use { input ->
            output.use { out ->
                onProgress(0L, total)
                while (true) {
                    if (isCanceled()) {
                        throw CancellationException("任务已取消")
                    }
                    val read = input.read(buffer)
                    if (read < 0) break
                    if (read == 0) continue
                    out.write(buffer, 0, read)
                    copied += read
                    onProgress(copied, total)
                }
                out.flush()
            }
        }
        if (isCanceled()) {
            throw CancellationException("任务已取消")
        }
        return copied
    }

    @Throws(IOException::class, CancellationException::class)
    fun openReadableSource(
        context: Context,
        uri: Uri,
        subDir: String = DEFAULT_STAGE_SUBDIR,
        isCanceled: () -> Boolean = { false },
        onProgress: (copied: Long, total: Long) -> Unit = { _, _ -> },
    ): SafReadableSource {
        if (isCanceled()) {
            throw CancellationException("任务已取消")
        }
        val displayName = queryDisplayName(context, uri)
        tryOpenDirectSeekableFd(context, uri, displayName)?.let { return it }

        val staged = stageUriToTemp(
            context = context,
            uri = uri,
            subDir = subDir,
            isCanceled = isCanceled,
            onProgress = onProgress,
        )
        return SafReadableSource(
            path = staged.absolutePath,
            displayName = displayName,
            isDirectFd = false,
        ) {
            deleteStagedFile(context, staged, subDir)
        }
    }

    private fun tryOpenDirectSeekableFd(
        context: Context,
        uri: Uri,
        displayName: String,
    ): SafReadableSource? {
        val pfd = runCatching {
            context.contentResolver.openFileDescriptor(uri, "r")
        }.getOrNull()
        if (pfd == null) {
            logDirectFdFallback(displayName, "openFileDescriptor returned null")
            return null
        }

        var handoff = false
        return try {
            val fd = pfd.fileDescriptor
            val st = Os.fstat(fd)
            if (st == null || !OsConstants.S_ISREG(st.st_mode) || st.st_size <= 0L) {
                logDirectFdFallback(
                    displayName,
                    "not regular seekable file (mode=${st?.st_mode}, size=${st?.st_size})",
                )
                return null
            }
            if (Os.lseek(fd, 0L, OsConstants.SEEK_CUR) < 0L) {
                logDirectFdFallback(displayName, "lseek returned negative offset")
                return null
            }
            val fdNum = pfd.fd
            if (fdNum < 0) {
                logDirectFdFallback(displayName, "invalid fd=$fdNum")
                return null
            }
            val fdPath = "/proc/self/fd/$fdNum"
            // Probe independent reopenability so native Rust threads calling File::open(fdPath)
            // are guaranteed to succeed under Android FUSE / SELinux policies.
            FileInputStream(fdPath).use { fis ->
                fis.channel.position(0L)
                if (fis.read() < 0) {
                    logDirectFdFallback(displayName, "empty read from $fdPath")
                    return null
                }
            }
            runCatching { Os.lseek(fd, 0L, OsConstants.SEEK_SET) }
            runCatching {
                android.util.Log.i(
                    "SafStorageBridge",
                    "Direct seekable FD opened: $fdPath ($displayName, ${st.st_size} B)",
                )
            }
            handoff = true
            SafReadableSource(
                path = fdPath,
                displayName = displayName,
                isDirectFd = true,
            ) {
                runCatching { pfd.close() }
            }
        } catch (t: Throwable) {
            logDirectFdFallback(displayName, "${t.javaClass.simpleName}: ${t.message}")
            null
        } finally {
            if (!handoff) {
                runCatching { pfd.close() }
            }
        }
    }

    private fun logDirectFdFallback(displayName: String, reason: String) {
        runCatching {
            android.util.Log.i(
                "SafStorageBridge",
                "Direct FD fallback to staging for $displayName ($reason)",
            )
        }
    }

    @Throws(IOException::class, CancellationException::class)
    fun stageUriToTemp(
        context: Context,
        uri: Uri,
        subDir: String = DEFAULT_STAGE_SUBDIR,
        isCanceled: () -> Boolean = { false },
        onProgress: (copied: Long, total: Long) -> Unit = { _, _ -> },
    ): File {
        val displayName = queryDisplayName(context, uri)
        val stageRoot = File(context.cacheDir, subDir)
        val slotDir = File(
            stageRoot,
            "s_${System.currentTimeMillis()}_${UUID.randomUUID().toString().take(6)}",
        )
        val destFile = File(slotDir, displayName)
        return try {
            copyUriToFile(
                context = context,
                uri = uri,
                destFile = destFile,
                isCanceled = isCanceled,
                onProgress = onProgress,
            )
        } catch (t: Throwable) {
            runCatching { slotDir.deleteRecursively() }
            throw t
        }
    }

    fun deleteStagedFile(
        context: Context,
        stagedFile: File?,
        subDir: String = DEFAULT_STAGE_SUBDIR,
    ) {
        if (stagedFile == null) return
        runCatching {
            val stageRoot = File(context.cacheDir, subDir).canonicalFile
            val parent = stagedFile.parentFile?.canonicalFile
            if (stagedFile.exists()) {
                stagedFile.delete()
            }
            val rootPrefix = if (stageRoot.path.endsWith(File.separatorChar)) {
                stageRoot.path
            } else {
                stageRoot.path + File.separatorChar
            }
            if (parent != null && parent != stageRoot && parent.path.startsWith(rootPrefix)) {
                parent.deleteRecursively()
            }
        }
    }

    fun clearStageCache(
        context: Context,
        subDir: String = DEFAULT_STAGE_SUBDIR,
    ): Long {
        val dir = File(context.cacheDir, subDir)
        if (!dir.exists()) return 0L
        val freed = computeDirectoryBytes(dir)
        runCatching {
            dir.listFiles()?.forEach { child ->
                child.deleteRecursively()
            }
        }
        return freed
    }

    fun computeDirectoryBytes(root: File): Long {
        if (!root.exists()) return 0L
        if (root.isFile) return root.length()
        var total = 0L
        val stack = ArrayDeque<File>()
        stack.addLast(root)
        while (stack.isNotEmpty()) {
            val current = stack.removeLast()
            val children = current.listFiles() ?: continue
            for (child in children) {
                if (child.isDirectory) {
                    stack.addLast(child)
                } else if (child.isFile) {
                    total += child.length()
                }
            }
        }
        return total
    }
}
