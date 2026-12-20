package dev.cervine.kitchen.data

import androidx.compose.runtime.Immutable
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.security.MessageDigest
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

enum class AppUpdateStatus {
    IDLE,
    CHECKING,
    UP_TO_DATE,
    AVAILABLE,
    DOWNLOADING,
    VERIFYING,
    READY,
    ERROR,
}

@Immutable
data class AppUpdateState(
    val status: AppUpdateStatus = AppUpdateStatus.IDLE,
    val currentVersion: String = "",
    val currentVersionCode: Int = 0,
    val latestVersion: String? = null,
    val latestVersionCode: Long? = null,
    val fileName: String? = null,
    val downloadUrl: String? = null,
    val sha256: String? = null,
    val sizeBytes: Long = 0L,
    val releaseNotes: String? = null,
    val publishedAtUtc: String? = null,
    val mandatory: Boolean = false,
    val downloadedBytes: Long = 0L,
    val progressPct: Int? = null,
    val downloadedApkPath: String? = null,
    val promptDismissed: Boolean = false,
    val error: String? = null,
)

@Serializable
data class ToolsIndexV1Dto(
    val schema: String = "",
    @SerialName("digest_sha256")
    val digestSha256: String = "",
    val tools: Map<String, ToolsIndexEntryDto> = emptyMap(),
)

@Serializable
data class ToolsIndexEntryDto(
    @SerialName("tool_id")
    val toolId: String = "",
    val version: String = "",
    @SerialName("version_code")
    val versionCode: Long? = null,
    @SerialName("file_name")
    val fileName: String = "",
    @SerialName("file_bytes")
    val fileBytes: Long = 0L,
    @SerialName("file_sha256")
    val fileSha256: String = "",
    @SerialName("download_path")
    val downloadPath: String = "",
    @SerialName("release_notes")
    val releaseNotes: String? = null,
    @SerialName("published_at_utc")
    val publishedAtUtc: String? = null,
    @SerialName("min_supported_version")
    val minSupportedVersion: String? = null,
    val mandatory: Boolean = false,
)

object KitchenUpdateManager {
    const val DEFAULT_INDEX_URL = "https://cervine.cc/tools-index-v1.json"
    const val TOOL_ID = "cervine-kitchen-android"
    private const val EXPECTED_SCHEMA = "cervine.tools-index/1"
    private const val MAX_APK_BYTES = 512L * 1024L * 1024L
    private const val MAX_REDIRECTS = 5
    private const val CONNECT_TIMEOUT_MS = 15_000
    private const val READ_TIMEOUT_MS = 30_000

    private val json = Json {
        ignoreUnknownKeys = true
    }

    class UpdateCanceledException : IOException("更新下载已取消")

    fun checkForUpdate(
        currentVersionName: String,
        currentVersionCode: Int,
        cacheDir: File,
        indexUrl: String = DEFAULT_INDEX_URL,
    ): AppUpdateState {
        require(isAllowedUrl(indexUrl)) { "更新索引地址必须使用 HTTPS" }
        val body = fetchTextFollowingRedirects(indexUrl)
        val parsed = json.decodeFromString<ToolsIndexV1Dto>(body)
        if (parsed.schema != EXPECTED_SCHEMA) {
            throw IOException("不支持的更新协议版本: ${parsed.schema}")
        }
        val entry = parsed.tools[TOOL_ID]
            ?: parsed.tools.values.firstOrNull { it.toolId == TOOL_ID }
            ?: throw IOException("更新清单中未包含 $TOOL_ID 条目")

        if (!isValidSha256Hex(entry.fileSha256)) {
            throw IOException("更新清单中的 SHA-256 校验值格式无效")
        }
        if (entry.fileBytes <= 0L || entry.fileBytes > MAX_APK_BYTES) {
            throw IOException("更新清单中的安装包大小无效")
        }
        val safeName = sanitizeFileName(entry.fileName)
        val downloadUrl = resolveDownloadUrl(indexUrl, entry.downloadPath)

        val isNewer = isRemoteNewer(
            currentVersionName = currentVersionName,
            currentVersionCode = currentVersionCode,
            remoteVersionName = entry.version,
            remoteVersionCode = entry.versionCode,
        )

        val updatesDir = File(cacheDir, "updates")
        val cachedApk = File(updatesDir, safeName)
        val cachedValid = isNewer && cachedApk.isFile &&
            verifyFileIntegrity(cachedApk, entry.fileBytes, entry.fileSha256)

        return AppUpdateState(
            status = when {
                !isNewer -> AppUpdateStatus.UP_TO_DATE
                cachedValid -> AppUpdateStatus.READY
                else -> AppUpdateStatus.AVAILABLE
            },
            currentVersion = currentVersionName,
            currentVersionCode = currentVersionCode,
            latestVersion = entry.version,
            latestVersionCode = entry.versionCode,
            fileName = safeName,
            downloadUrl = downloadUrl,
            sha256 = entry.fileSha256.lowercase(),
            sizeBytes = entry.fileBytes,
            releaseNotes = entry.releaseNotes?.takeIf { it.isNotBlank() },
            publishedAtUtc = entry.publishedAtUtc?.takeIf { it.isNotBlank() },
            mandatory = entry.mandatory,
            downloadedBytes = if (cachedValid) entry.fileBytes else 0L,
            progressPct = if (cachedValid) 100 else 0,
            downloadedApkPath = if (cachedValid) cachedApk.absolutePath else null,
            promptDismissed = false,
            error = null,
        )
    }

    fun downloadAndVerifyApk(
        downloadUrl: String,
        fileName: String,
        expectedSizeBytes: Long,
        expectedSha256: String,
        cacheDir: File,
        isCanceled: () -> Boolean,
        onProgress: (downloadedBytes: Long, totalBytes: Long) -> Unit,
        onVerifying: () -> Unit,
    ): File {
        require(isAllowedUrl(downloadUrl)) { "下载地址必须使用 HTTPS" }
        require(isValidSha256Hex(expectedSha256)) { "SHA-256 校验值格式无效" }
        require(expectedSizeBytes in 1L..MAX_APK_BYTES) { "安装包大小超出限制" }

        val safeName = sanitizeFileName(fileName)
        val updatesDir = File(cacheDir, "updates").apply { mkdirs() }
        val finalApk = File(updatesDir, safeName)
        val partFile = File(updatesDir, "$safeName.part")
        if (partFile.exists()) partFile.delete()

        if (finalApk.isFile && verifyFileIntegrity(finalApk, expectedSizeBytes, expectedSha256)) {
            onProgress(expectedSizeBytes, expectedSizeBytes)
            return finalApk
        }

        val conn = openConnectionFollowingRedirects(downloadUrl)
        try {
            val digest = MessageDigest.getInstance("SHA-256")
            var downloaded = 0L
            val buf = ByteArray(64 * 1024)
            var lastEmit = 0L

            conn.inputStream.use { input ->
                FileOutputStream(partFile).use { output ->
                    while (true) {
                        if (isCanceled()) {
                            throw UpdateCanceledException()
                        }
                        val n = input.read(buf)
                        if (n <= 0) break
                        downloaded += n.toLong()
                        if (downloaded > expectedSizeBytes) {
                            throw IOException("下载体积超出清单声明大小，已中止")
                        }
                        output.write(buf, 0, n)
                        digest.update(buf, 0, n)
                        val now = System.currentTimeMillis()
                        if (now - lastEmit >= 120L || downloaded == expectedSizeBytes) {
                            lastEmit = now
                            onProgress(downloaded, expectedSizeBytes)
                        }
                    }
                    output.fd.sync()
                }
            }

            if (isCanceled()) {
                throw UpdateCanceledException()
            }
            onVerifying()

            if (downloaded != expectedSizeBytes) {
                throw IOException("安装包体积不匹配（期望 $expectedSizeBytes B，实际 $downloaded B）")
            }
            val actualHex = digest.digest().joinToString("") { "%02x".format(it) }
            if (!actualHex.equals(expectedSha256, ignoreCase = true)) {
                throw IOException("SHA-256 完整性校验失败，已删除损坏安装包")
            }

            if (finalApk.exists() && !finalApk.delete()) {
                throw IOException("无法清理旧安装包缓存")
            }
            if (!partFile.renameTo(finalApk)) {
                throw IOException("保存已校验安装包失败")
            }
            // Clean stale older APKs in cacheDir/updates
            updatesDir.listFiles()?.forEach { f ->
                if (f.isFile && f.name != finalApk.name) {
                    f.delete()
                }
            }
            return finalApk
        } catch (t: Throwable) {
            partFile.delete()
            throw t
        } finally {
            conn.disconnect()
        }
    }

    fun verifyFileIntegrity(file: File, expectedSizeBytes: Long, expectedSha256: String): Boolean {
        if (!file.isFile || file.length() != expectedSizeBytes) return false
        val digest = MessageDigest.getInstance("SHA-256")
        val buf = ByteArray(64 * 1024)
        FileInputStream(file).use { input ->
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                digest.update(buf, 0, n)
            }
        }
        val actual = digest.digest().joinToString("") { "%02x".format(it) }
        return actual.equals(expectedSha256, ignoreCase = true)
    }

    fun isRemoteNewer(
        currentVersionName: String,
        currentVersionCode: Int,
        remoteVersionName: String,
        remoteVersionCode: Long?,
    ): Boolean {
        if (remoteVersionCode != null && remoteVersionCode > 0L && currentVersionCode > 0) {
            if (remoteVersionCode > currentVersionCode.toLong()) return true
            if (remoteVersionCode < currentVersionCode.toLong()) return false
        }
        val cleanLocal = currentVersionName.substringBefore('-')
        return compareSemver(cleanLocal, remoteVersionName) < 0
    }

    fun compareSemver(a: String, b: String): Int {
        fun parse(raw: String): Pair<List<Long>, String?> {
            val clean = raw.trim().trimStart('v', 'V')
            val dashIdx = clean.indexOf('-')
            val core = if (dashIdx >= 0) clean.substring(0, dashIdx) else clean
            val pre = if (dashIdx >= 0) clean.substring(dashIdx + 1).lowercase() else null
            val nums = core.split('.').map { it.toLongOrNull() ?: 0L }
            return nums to pre
        }
        val (aNums, aPre) = parse(a)
        val (bNums, bPre) = parse(b)
        val maxLen = maxOf(aNums.size, bNums.size)
        for (i in 0 until maxLen) {
            val av = aNums.getOrElse(i) { 0L }
            val bv = bNums.getOrElse(i) { 0L }
            if (av != bv) return av.compareTo(bv)
        }
        return when {
            aPre == null && bPre == null -> 0
            aPre != null && bPre == null -> -1
            aPre == null && bPre != null -> 1
            else -> aPre!!.compareTo(bPre!!)
        }
    }

    internal fun resolveDownloadUrl(indexUrl: String, downloadPath: String): String {
        val clean = downloadPath.trim()
        if (!clean.startsWith("/tools/") || clean.contains("..") || clean.any { it.isWhitespace() }) {
            throw IOException("更新下载地址路径不合法")
        }
        val base = URI(indexUrl)
        return URI(base.scheme, base.authority, clean, null, null).toString()
    }

    private fun isAllowedUrl(raw: String): Boolean {
        val lower = raw.trim().lowercase()
        return lower.startsWith("https://") ||
            lower.startsWith("http://127.0.0.1:") ||
            lower.startsWith("http://localhost:")
    }

    private fun isValidSha256Hex(raw: String): Boolean =
        raw.length == 64 && raw.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }

    private fun sanitizeFileName(raw: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() ||
            trimmed.contains('/') ||
            trimmed.contains('\\') ||
            trimmed.contains("..") ||
            trimmed.startsWith('.')
        ) {
            throw IOException("更新文件名不合法")
        }
        return trimmed
    }

    private fun fetchTextFollowingRedirects(urlStr: String): String {
        val conn = openConnectionFollowingRedirects(urlStr)
        return try {
            conn.inputStream.bufferedReader(Charsets.UTF_8).use { it.readText() }
        } finally {
            conn.disconnect()
        }
    }

    private fun openConnectionFollowingRedirects(initialUrl: String): HttpURLConnection {
        var current = initialUrl
        repeat(MAX_REDIRECTS + 1) {
            if (!isAllowedUrl(current)) {
                throw IOException("重定向目标地址必须使用 HTTPS")
            }
            val conn = (URL(current).openConnection() as HttpURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = CONNECT_TIMEOUT_MS
                readTimeout = READ_TIMEOUT_MS
                requestMethod = "GET"
                setRequestProperty("User-Agent", "Cervine-Kitchen-Android/Updater")
                setRequestProperty("Accept", "*/*")
            }
            val code = conn.responseCode
            if (code in listOf(301, 302, 303, 307, 308)) {
                val loc = conn.getHeaderField("Location")
                conn.disconnect()
                if (loc.isNullOrBlank()) {
                    throw IOException("服务器重定向响应缺少 Location")
                }
                current = URI(current).resolve(loc).toString()
                return@repeat
            }
            if (code !in 200..299) {
                conn.disconnect()
                throw IOException("更新服务返回 HTTP $code")
            }
            return conn
        }
        throw IOException("更新下载重定向次数过多")
    }
}
