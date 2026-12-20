package dev.cervine.kitchen.data

import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Verifies kotlinx.serialization JSON contract alignment between Android Kotlin DTOs
 * and Rust serde payloads from `ck-android-ffi`, `ck-engine`, and `ck-oem`.
 */
class KitchenModelsTest {

    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    @Test
    fun workspaceStorageStatsDecodesRustPayload() {
        val payload = """
            {
              "workRoot": "/data/user/0/dev.cervine.kitchen/files/work",
              "usedBytes": 4294967296,
              "availableBytes": 32212254720,
              "totalBytes": 256000000000,
              "projectCount": 3
            }
        """.trimIndent()
        val parsed = json.decodeFromString<WorkspaceStorageStats>(payload)
        assertEquals("/data/user/0/dev.cervine.kitchen/files/work", parsed.workRoot)
        assertEquals(4294967296L, parsed.usedBytes)
        assertEquals(32212254720L, parsed.availableBytes)
        assertEquals(256000000000L, parsed.totalBytes)
        assertEquals(3, parsed.projectCount)
        assertEquals(parsed, json.decodeFromString<WorkspaceStorageStats>(json.encodeToString(parsed)))
    }

    @Test
    fun projectsListAndProjectDetailSummaryDecodeRustPayloads() {
        val listPayload = """
            {
              "activeProject": "songyuan_os4",
              "projects": [
                {
                  "name": "songyuan_os4",
                  "path": "/data/user/0/dev.cervine.kitchen/files/work/songyuan_os4",
                  "outputPath": "/data/user/0/dev.cervine.kitchen/files/work/songyuan_os4/out",
                  "partitionCount": 6,
                  "unpackedCount": 2,
                  "totalBytes": 6442450944,
                  "modifiedAt": "2026-12-19T12:30:00Z"
                }
              ]
            }
        """.trimIndent()
        val listDto = json.decodeFromString<ProjectsListDto>(listPayload)
        assertEquals("songyuan_os4", listDto.activeProject)
        assertEquals(1, listDto.projects.size)
        assertEquals(6, listDto.projects.first().partitionCount)
        assertEquals(2, listDto.projects.first().unpackedCount)

        val detailPayload = """
            {
              "project": "songyuan_os4",
              "workPath": "/data/user/0/dev.cervine.kitchen/files/work/songyuan_os4",
              "outputPath": "/data/user/0/dev.cervine.kitchen/files/work/songyuan_os4/out",
              "totalBytes": 6442450944,
              "fileCount": 14820,
              "dirCount": 912,
              "device": {
                "brand": "Xiaomi",
                "manufacturer": "Xiaomi",
                "model": "25042PN24C",
                "marketName": "Xiaomi 15S Pro",
                "device": "songyuan",
                "androidVersion": "16",
                "sdkVersion": "36",
                "osVersion": "OS4.0.2.0.WODCNXM",
                "incremental": "OS4.0.2.0.WODCNXM",
                "securityPatch": "2026-12-01",
                "buildDate": "2026-12-15",
                "abi": "arm64-v8a",
                "fingerprint": "Xiaomi/songyuan/songyuan:16/BP2A/OS4.0.2.0.WODCNXM:user/release-keys"
              },
              "partitions": [
                {
                  "name": "system",
                  "fileName": "system",
                  "path": "/data/user/0/dev.cervine.kitchen/files/work/songyuan_os4/system",
                  "kind": "dir",
                  "format": "erofs",
                  "sizeBytes": 2147483648,
                  "hasFsConfig": true,
                  "hasFileContexts": true,
                  "fsTypeHint": "erofs",
                  "inOutput": false
                },
                {
                  "name": "vendor",
                  "fileName": "vendor.img",
                  "path": "/data/user/0/dev.cervine.kitchen/files/work/songyuan_os4/vendor.img",
                  "kind": "image",
                  "format": "erofs",
                  "sizeBytes": 1073741824,
                  "hasFsConfig": false,
                  "hasFileContexts": false,
                  "fsTypeHint": "erofs",
                  "inOutput": false
                }
              ]
            }
        """.trimIndent()
        val detail = json.decodeFromString<ProjectDetailSummaryDto>(detailPayload)
        assertEquals("songyuan_os4", detail.project)
        assertTrue(detail.device.hasAnyValue())
        assertEquals("songyuan", detail.device.device)
        assertEquals(2, detail.partitions.size)
        assertTrue(detail.partitions[0].isUnpackedDir)
        assertFalse(detail.partitions[1].isUnpackedDir)
        assertFalse(DeviceBuildInfoDto().hasAnyValue())
    }

    @Test
    fun partitionDetailsDecodesSectionsAndRows() {
        val payload = """
            {
              "name": "system",
              "format": "erofs",
              "sizeBytes": 2147483648,
              "sections": [
                {
                  "title": "EROFS Superblock",
                  "rows": [
                    { "key": "Block Size", "value": "4096" },
                    { "key": "Compression", "value": "lz4hc" }
                  ]
                }
              ]
            }
        """.trimIndent()
        val details = json.decodeFromString<PartitionDetailsDto>(payload)
        assertEquals("system", details.name)
        assertEquals("erofs", details.format)
        assertEquals(1, details.sections.size)
        assertEquals(2, details.sections.first().rows.size)
        assertEquals("lz4hc", details.sections.first().rows[1].value)
    }

    @Test
    fun byteCalcAndVbmetaDecodeSnakeCaseRustFields() {
        val bytePayload = """
            {
              "bytes": 9126805504,
              "aligned4k": 9126805504,
              "aligned1m": 9126805504,
              "hex": "0x220000000",
              "human": "8.50 GiB",
              "sectors512": 17825792,
              "blocks4k": 2228224,
              "formatted_table": "B            9126805504\nHex          0x220000000"
            }
        """.trimIndent()
        val calc = json.decodeFromString<ByteCalcResultDto>(bytePayload)
        assertEquals(9126805504uL, calc.bytes)
        assertEquals("0x220000000", calc.hex)
        assertTrue(calc.formattedTable.contains("9126805504"))

        val vbmetaPayload = """
            {
              "magic": "AVB0",
              "libavb_version_major": 1,
              "libavb_version_minor": 2,
              "algorithm_type": 2,
              "rollback_index": 17,
              "flags": 3,
              "release_string": "avbtool 1.2.0",
              "hashtree_disabled": true,
              "verification_disabled": true
            }
        """.trimIndent()
        val vbmeta = json.decodeFromString<VbmetaInfoDto>(vbmetaPayload)
        assertEquals("AVB0", vbmeta.magic)
        assertEquals(1u, vbmeta.libavbVersionMajor)
        assertEquals(2u, vbmeta.libavbVersionMinor)
        assertEquals(2u, vbmeta.algorithmType)
        assertEquals(17uL, vbmeta.rollbackIndex)
        assertEquals(3u, vbmeta.flags)
        assertEquals("avbtool 1.2.0", vbmeta.releaseString)
        assertTrue(vbmeta.hashtreeDisabled)
        assertTrue(vbmeta.verificationDisabled)
    }

    @Test
    fun unsignedToolValuesPreserveTheirFullRange() {
        val calc = json.decodeFromString<ByteCalcResultDto>(
            """{"bytes":18446744073709551615,"aligned4k":9223372036854775808,"aligned1m":9223372036854775808,
                "sectors512":18446744073709551615,"blocks4k":18446744073709551615}""",
        )
        assertEquals(ULong.MAX_VALUE, calc.bytes)
        assertEquals(1uL shl 63, calc.aligned4k)
        assertEquals(calc.aligned4k, calc.aligned1m)
        assertEquals(ULong.MAX_VALUE, calc.sectors512)
        assertEquals(ULong.MAX_VALUE, calc.blocks4k)
        val vbmeta = json.decodeFromString<VbmetaInfoDto>(
            """{"flags":4294967295,"libavb_version_major":2147483648,"libavb_version_minor":4294967295,
                "algorithm_type":4294967295,"rollback_index":18446744073709551615}""",
        )
        assertEquals(UInt.MAX_VALUE, vbmeta.flags)
        assertEquals(1u shl 31, vbmeta.libavbVersionMajor)
        assertEquals(UInt.MAX_VALUE, vbmeta.libavbVersionMinor)
        assertEquals(UInt.MAX_VALUE, vbmeta.algorithmType)
        assertEquals(ULong.MAX_VALUE, vbmeta.rollbackIndex)
        assertEquals(vbmeta, json.decodeFromString<VbmetaInfoDto>(json.encodeToString(vbmeta)))
    }

    @Test
    fun mpkCompressedBytesDistinguishUnknownAndZero() {
        val mpk = json.decodeFromString<MpkInspectResultDto>(
            """{"entries":[{"path":"a"},{"path":"b","compressedBytes":null},
                {"path":"c","compressedBytes":0},{"path":"d","compressedBytes":8192}]}""",
        )
        assertEquals(listOf(null, null, 0L, 8192L), mpk.entries.map { it.compressedBytes })
    }

    @Test
    fun toolStatusAndApkScanDecodeCorrectly() {
        val toolsPayload = """
            [
              {
                "name": "erofs-rs",
                "available": true,
                "builtin": true,
                "path": null,
                "version": "pure-rust"
              },
              {
                "name": "lpmake-rs",
                "available": true,
                "builtin": true,
                "version": "1.0"
              }
            ]
        """.trimIndent()
        val tools = json.decodeFromString<List<ToolStatusDto>>(toolsPayload)
        assertEquals(2, tools.size)
        assertTrue(tools.all { it.builtin && it.available })

        val apkPayload = """
            {
              "items": [
                {
                  "id": "apk-1",
                  "packageName": "com.miui.analytics",
                  "label": "Analytics",
                  "versionName": "2.9.1",
                  "versionCode": 20901,
                  "minSdk": 31,
                  "targetSdk": 35,
                  "partition": "product",
                  "category": "app",
                  "relPath": "product/app/AnalyticsCore/AnalyticsCore.apk",
                  "sizeBytes": 4823104,
                  "iconDataUrl": "data:image/png;base64,iVBORw0KGgo="
                }
              ],
              "backupCount": 2
            }
        """.trimIndent()
        val scan = json.decodeFromString<ApkScanResultDto>(apkPayload)
        assertEquals(1, scan.items.size)
        assertEquals(2, scan.backupCount)
        assertEquals("com.miui.analytics", scan.items.first().packageName)
        assertEquals("data:image/png;base64,iVBORw0KGgo=", scan.items.first().iconDataUrl)
    }

    @Test
    fun packAndPackSuperRequestsSerializeToCamelCaseRustContract() {
        val packReq = PackRequestDto(
            partitions = listOf("system", "product"),
            outputFormat = "sparse",
            fsConvert = true,
            targetFs = "erofs",
            erofsCompression = "lz4hc",
            erofsLevel = 9,
            ext4Packer = "builtin",
            patchFsConfig = true,
            patchFileContexts = true,
            removeSourceDir = false,
        )
        val packEncoded = json.encodeToString(packReq)
        val packObj = json.decodeFromString<JsonObject>(packEncoded)
        assertEquals("sparse", packObj["outputFormat"]!!.jsonPrimitive.content)
        assertEquals("erofs", packObj["targetFs"]!!.jsonPrimitive.content)
        assertEquals("builtin", packObj["ext4Packer"]!!.jsonPrimitive.content)
        assertEquals(2, packObj["partitions"]!!.jsonArray.size)
        assertEquals(packReq, json.decodeFromString<PackRequestDto>(packEncoded))

        val superReq = PackSuperRequestDto(
            partitions = listOf("system.img", "vendor.img"),
            groupName = "qti_dynamic_partitions",
            superSizeBytes = 9126805504L,
            slotMode = "virtual_ab",
            sparse = true,
            readonly = true,
        )
        val superEncoded = json.encodeToString(superReq)
        val superObj = json.decodeFromString<JsonObject>(superEncoded)
        assertEquals("qti_dynamic_partitions", superObj["groupName"]!!.jsonPrimitive.content)
        assertEquals(9126805504L, superObj["superSizeBytes"]!!.jsonPrimitive.long)
        assertEquals("virtual_ab", superObj["slotMode"]!!.jsonPrimitive.content)
        assertTrue(superObj["sparse"]!!.jsonPrimitive.boolean)
        assertEquals(superReq, json.decodeFromString<PackSuperRequestDto>(superEncoded))
    }

    @Test
    fun importRequestSerializesOptionalSourceNameCompatibly() {
        val repoJson = Json {
            ignoreUnknownKeys = true
            encodeDefaults = true
            explicitNulls = false
        }

        val withName = ImportRequestDto(
            sourcePath = "/proc/self/fd/74",
            sourceName = "miui_SONGYUAN_OS4.zip",
            autoUnpack = true,
        )
        val encodedWithName = repoJson.encodeToString(withName)
        val objWithName = repoJson.decodeFromString<JsonObject>(encodedWithName)
        assertEquals("/proc/self/fd/74", objWithName["sourcePath"]!!.jsonPrimitive.content)
        assertEquals("miui_SONGYUAN_OS4.zip", objWithName["sourceName"]!!.jsonPrimitive.content)
        assertTrue(objWithName["autoUnpack"]!!.jsonPrimitive.boolean)
        assertEquals(withName, repoJson.decodeFromString<ImportRequestDto>(encodedWithName))

        val withoutName = ImportRequestDto(sourcePath = "/tmp/payload.bin")
        val encodedWithoutName = repoJson.encodeToString(withoutName)
        val objWithoutName = repoJson.decodeFromString<JsonObject>(encodedWithoutName)
        assertEquals("/tmp/payload.bin", objWithoutName["sourcePath"]!!.jsonPrimitive.content)
        assertFalse(objWithoutName.containsKey("sourceName"))
        assertEquals(withoutName, repoJson.decodeFromString<ImportRequestDto>(encodedWithoutName))
    }

    @Test
    fun partitionEntryRecognizesRustDirectoryKindAsUnpackedDir() {
        val dirEntry = PartitionEntryDto(
            name = "vendor",
            fileName = "vendor",
            path = "/work/qa_rom/vendor",
            kind = "directory",
            format = "erofs",
        )
        val imgEntry = PartitionEntryDto(
            name = "vendor",
            fileName = "vendor.img",
            path = "/work/qa_rom/vendor.img",
            kind = "image",
            format = "erofs",
        )
        assertTrue(dirEntry.isUnpackedDir)
        assertTrue(dirEntry.copy(kind = "dir").isUnpackedDir)
        assertTrue(dirEntry.copy(kind = "unpacked").isUnpackedDir)
        assertFalse(imgEntry.isUnpackedDir)
    }
}
