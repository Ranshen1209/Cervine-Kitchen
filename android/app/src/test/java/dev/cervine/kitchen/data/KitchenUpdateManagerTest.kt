package dev.cervine.kitchen.data

import java.io.BufferedReader
import java.io.Closeable
import java.io.File
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.net.SocketException
import java.security.MessageDigest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class KitchenUpdateManagerTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    @Test
    fun versionComparisonHandlesVersionCodeAndSemver() {
        assertTrue(KitchenUpdateManager.isRemoteNewer("0.3.1", 301, "0.3.2", 302L))
        assertFalse(KitchenUpdateManager.isRemoteNewer("0.3.1", 301, "0.3.1", 301L))
        assertFalse(KitchenUpdateManager.isRemoteNewer("0.3.2", 302, "0.3.1", 301L))
        assertTrue(KitchenUpdateManager.isRemoteNewer("0.3.1-debug", 301, "0.3.2", null))
        assertEquals(0, KitchenUpdateManager.compareSemver("v0.3.1", "0.3.1"))
        assertTrue(KitchenUpdateManager.compareSemver("0.3.1-rc.1", "0.3.1") < 0)
    }

    @Test
    fun checkDownloadAndVerifyApkEndToEndAndRejectCorruptSha() {
        val apkBytes = "synthetic-cervine-kitchen-android-apk-bytes".toByteArray()
        val sha256 = MessageDigest.getInstance("SHA-256")
            .digest(apkBytes)
            .joinToString("") { "%02x".format(it) }
        val indexBody = """
            {
              "schema": "cervine.tools-index/1",
              "digest_sha256": "551d90093dc3f0b28f82f0a53b4127003f1fb64e5901c602d99d3bb973ef6e31",
              "tools": {
                "cervine-kitchen-android": {
                  "tool_id": "cervine-kitchen-android",
                  "version": "0.4.0",
                  "version_code": 400,
                  "file_name": "cervine-kitchen-0.4.0.apk",
                  "file_bytes": ${apkBytes.size},
                  "file_sha256": "$sha256",
                  "download_path": "/tools/cervine-kitchen-android",
                  "release_notes": "新增分层目录与自动更新",
                  "published_at_utc": "2026-12-20T09:30:00Z"
                }
              }
            }
        """.trimIndent().toByteArray(Charsets.UTF_8)

        LoopbackHttpServer { path ->
            when (path) {
                "/tools-index-v1.json" -> MockResponse(
                    status = "200 OK",
                    headers = mapOf("Content-Type" to "application/json"),
                    body = indexBody,
                )
                "/tools/cervine-kitchen-android" -> MockResponse(
                    status = "302 Found",
                    headers = mapOf("Location" to "/cdn/cervine-kitchen-0.4.0.apk"),
                )
                "/cdn/cervine-kitchen-0.4.0.apk" -> MockResponse(
                    status = "200 OK",
                    headers = mapOf("Content-Type" to "application/vnd.android.package-archive"),
                    body = apkBytes,
                )
                else -> MockResponse(status = "404 Not Found")
            }
        }.use { server ->
            val baseUrl = "http://127.0.0.1:${server.port}"
            val cacheDir = tempFolder.newFolder("cache")

            val checked = KitchenUpdateManager.checkForUpdate(
                currentVersionName = "0.3.1",
                currentVersionCode = 301,
                cacheDir = cacheDir,
                indexUrl = "$baseUrl/tools-index-v1.json",
            )
            assertEquals(AppUpdateStatus.AVAILABLE, checked.status)
            assertEquals("0.4.0", checked.latestVersion)
            assertEquals(400L, checked.latestVersionCode)
            assertEquals("新增分层目录与自动更新", checked.releaseNotes)

            var sawVerifying = false
            val downloaded = KitchenUpdateManager.downloadAndVerifyApk(
                downloadUrl = checked.downloadUrl!!,
                fileName = checked.fileName!!,
                expectedSizeBytes = checked.sizeBytes,
                expectedSha256 = checked.sha256!!,
                cacheDir = cacheDir,
                isCanceled = { false },
                onProgress = { _, _ -> },
                onVerifying = { sawVerifying = true },
            )
            assertTrue(sawVerifying)
            assertTrue(downloaded.isFile)
            assertEquals(apkBytes.size.toLong(), downloaded.length())

            val rechecked = KitchenUpdateManager.checkForUpdate(
                currentVersionName = "0.3.1",
                currentVersionCode = 301,
                cacheDir = cacheDir,
                indexUrl = "$baseUrl/tools-index-v1.json",
            )
            assertEquals(AppUpdateStatus.READY, rechecked.status)

            val badCache = tempFolder.newFolder("bad-cache")
            var failed = false
            try {
                KitchenUpdateManager.downloadAndVerifyApk(
                    downloadUrl = checked.downloadUrl!!,
                    fileName = "bad.apk",
                    expectedSizeBytes = checked.sizeBytes,
                    expectedSha256 = "0".repeat(64),
                    cacheDir = badCache,
                    isCanceled = { false },
                    onProgress = { _, _ -> },
                    onVerifying = {},
                )
            } catch (e: Exception) {
                failed = e.message?.contains("SHA-256") == true
            }
            assertTrue(failed)
            assertFalse(File(badCache, "updates/bad.apk").exists())
        }
    }

    private data class MockResponse(
        val status: String,
        val headers: Map<String, String> = emptyMap(),
        val body: ByteArray = ByteArray(0),
    )

    private class LoopbackHttpServer(
        private val handler: (String) -> MockResponse,
    ) : Closeable {
        private val serverSocket = ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
        val port: Int get() = serverSocket.localPort
        private val worker = Thread {
            while (!serverSocket.isClosed) {
                val client = try {
                    serverSocket.accept()
                } catch (_: SocketException) {
                    break
                }
                client.use { socket ->
                    val reader = BufferedReader(InputStreamReader(socket.getInputStream(), Charsets.ISO_8859_1))
                    val requestLine = reader.readLine() ?: return@use
                    while (true) {
                        val header = reader.readLine() ?: break
                        if (header.isEmpty()) break
                    }
                    val path = requestLine.split(" ").getOrNull(1).orEmpty()
                    val response = handler(path)
                    val out = socket.getOutputStream()
                    val headerText = buildString {
                        append("HTTP/1.1 ").append(response.status).append("\r\n")
                        append("Content-Length: ").append(response.body.size).append("\r\n")
                        append("Connection: close\r\n")
                        for ((k, v) in response.headers) {
                            append(k).append(": ").append(v).append("\r\n")
                        }
                        append("\r\n")
                    }
                    out.write(headerText.toByteArray(Charsets.ISO_8859_1))
                    if (response.body.isNotEmpty()) {
                        out.write(response.body)
                    }
                    out.flush()
                }
            }
        }.apply {
            isDaemon = true
            start()
        }

        override fun close() {
            serverSocket.close()
            worker.join(1000)
        }
    }
}
