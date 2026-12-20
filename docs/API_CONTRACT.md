# Cervine Kitchen HTTP & WebSocket API Contract

Base URL: same-origin (`/api/...`) when served by `ck-desktop` (`axum`), or proxied from Vite dev server (`/api` and `/ws` -> `http://127.0.0.1:17880`).
All JSON fields use `camelCase`. All destructive operations require explicit confirmation in the UI before invoking the endpoint.

## 1. System & Window Controls

- `GET /api/health`
  - Response: `{ "ok": true, "version": "0.1.0", "platform": "windows", "arch": "x86_64", "frameless": true, "workRoot": "..." }`
- `POST /api/window/action`
  - Body: `{ "action": "minimize" | "maximize" | "close" | "drag" }`
  - Response: `{ "ok": true }`
- `POST /api/dialog/pick`
  - Body: `{ "kind": "file" | "files" | "folder" | "save", "title"?: string, "filters"?: [{ "name": string, "extensions": string[] }], "defaultName"?: string }`
  - Response: `{ "ok": true, "paths": string[] }` (empty array if canceled)
- `POST /api/shell/open-path`
  - Body: `{ "path": string }`
  - Response: `{ "ok": true }`

## 2. Settings & Toolchain

- `GET /api/settings`
  - Response:
    ```json
    {
      "workRoot": "string",
      "projectStructure": "single" | "split",
      "autoUnpack": false,
      "selinuxPatch": true,
      "threads": 0,
      "externalToolsDir": "string",
      "activeProject": "string | null"
    }
    ```
- `PUT /api/settings`
  - Body: partial or full Settings object
  - Response: updated Settings object
- `GET /api/toolchains`
  - Response:
    ```json
    {
      "tools": [
        { "name": "mkfs.erofs", "available": true, "builtin": false, "path": "...", "version": "..." }
      ]
    }
    ```

## 3. Projects & Workspace Overview

- `GET /api/projects`
  - Response:
    ```json
    {
      "activeProject": "string | null",
      "projects": [
        {
          "name": "string",
          "path": "string",
          "outputPath": "string",
          "partitionCount": 12,
          "unpackedCount": 4,
          "totalBytes": 1234567890,
          "modifiedAt": "2026-12-19T10:00:00Z"
        }
      ]
    }
    ```
- `POST /api/projects`
  - Body: `{ "name": string }`
  - Response: `{ "project": ProjectSummary }`
- `POST /api/projects/select`
  - Body: `{ "name": string }`
  - Response: `{ "activeProject": string }`
- `POST /api/projects/{name}/rename`
  - Body: `{ "newName": string }`
  - Response: `{ "project": ProjectSummary }`
- `DELETE /api/projects/{name}`
  - Response: `{ "ok": true }`
- `GET /api/projects/{name}/summary`
  - Response:
    ```json
    {
      "project": "string",
      "workPath": "string",
      "outputPath": "string",
      "totalBytes": 0,
      "fileCount": 0,
      "dirCount": 0,
      "device": {
        "brand": "string | null",
        "manufacturer": "string | null",
        "model": "string | null",
        "marketName": "string | null",
        "device": "string | null",
        "androidVersion": "string | null",
        "sdkVersion": "string | null",
        "osVersion": "string | null",
        "incremental": "string | null",
        "securityPatch": "string | null",
        "buildDate": "string | null",
        "abi": "string | null",
        "fingerprint": "string | null"
      },
      "partitions": [ /* PartitionEntry[] */ ]
    }
    ```
- `GET /api/projects/{name}/partitions`
  - Response:
    ```json
    {
      "partitions": [
        {
          "name": "system",
          "fileName": "system.img",
          "path": "...",
          "kind": "image" | "directory" | "archive" | "super" | "payload",
          "format": "erofs" | "ext4" | "sparse" | "f2fs" | "boot" | "vendor_boot" | "dtbo" | "super" | "payload" | "dat" | "br" | "zstd" | "logo" | "vbmeta" | "gpt" | "unknown",
          "sizeBytes": 1073741824,
          "hasFsConfig": true,
          "hasFileContexts": true,
          "fsTypeHint": "erofs",
          "inOutput": false
        }
      ]
    }
    ```
- `GET /api/projects/{name}/partitions/{part}/details`
  - Response: `{ "name": string, "format": string, "sizeBytes": number, "sections": [{ "title": string, "rows": [{ "key": string, "value": string }] }] }`
- `DELETE /api/projects/{name}/partitions/{part}`
  - Response: `{ "ok": true }`

## 4. ROM / Partition Operations (All Return Async Job Handle `{ "jobId": string }`)

- `POST /api/projects/{name}/import`
  - Body: `{ "sourcePath": string, "autoUnpack"?: boolean }`
  - Imports a ROM ZIP / payload.bin / super.img / OEM container (PAC/KDZ/DZ/APP/NB0/AML/Allwinner/Tar/Gzip/etc.) or raw image into the project.
- `POST /api/projects/{name}/unpack`
  - Body: `{ "partitions": string[], "sourceKind"?: "auto" | "payload" | "super" | "update_app", "deleteSource"?: boolean }`
- `POST /api/projects/{name}/pack`
  - Body:
    ```json
    {
      "partitions": ["system", "product"],
      "outputFormat": "raw" | "sparse" | "dat" | "br",
      "fsConvert": false,
      "originFs": "ext4" | "erofs" | "f2fs",
      "targetFs": "erofs" | "ext4" | "f2fs",
      "erofsCompression": "lz4hc" | "lz4" | "lzma" | "zstd" | "deflate" | "none",
      "erofsLevel": 9,
      "erofsLegacyCompress": false,
      "ext4Packer": "mke2fs" | "make_ext4fs" | "builtin_resize",
      "ext4KeepOriginSize": false,
      "f2fsReadOnly": false,
      "f2fsCompress": false,
      "brotliQuality": 4,
      "datVersion": 4,
      "utcTimestamp": null,
      "patchFsConfig": true,
      "patchFileContexts": true,
      "removeSourceDir": false
    }
    ```
- `POST /api/projects/{name}/convert`
  - Body:
    ```json
    {
      "files": ["system.img"],
      "srcFormat": "auto" | "raw" | "sparse" | "dat" | "br" | "zstd",
      "dstFormat": "raw" | "sparse" | "dat" | "br" | "zstd",
      "brotliQuality": 4,
      "zstdLevel": 5,
      "datVersion": 4,
      "deleteSource": false
    }
    ```
- `POST /api/projects/{name}/pack-super`
  - Body:
    ```json
    {
      "partitions": ["system", "vendor", "product", "system_ext"],
      "groupName": "qti_dynamic_partitions",
      "blockDeviceName": "super",
      "superSizeBytes": 9126805504,
      "slotMode": "a_only" | "virtual_ab" | "ab",
      "sparse": true,
      "readonly": true,
      "deleteSource": false
    }
    ```
- `POST /api/projects/{name}/pack-zip`
  - Body: `{ "outputPath"?: string, "hybridMode": boolean, "deviceCode"?: string, "zstdThresholdMb"?: number }`
- `POST /api/projects/{name}/patch-metadata`
  - Body: `{ "partitions": string[], "patchFsConfig": boolean, "patchFileContexts": boolean }`

## 5. APK Manager

- `GET /api/projects/{name}/apks`
  - Response:
    ```json
    {
      "apks": [
        {
          "id": "string",
          "packageName": "string",
          "label": "string",
          "versionName": "string",
          "versionCode": 0,
          "minSdk": 0,
          "targetSdk": 0,
          "partition": "product",
          "category": "priv-app" | "app" | "data-app" | "overlay" | "other",
          "relPath": "string",
          "sizeBytes": 0,
          "iconDataUrl": "string | null"
        }
      ],
      "backupCount": 0
    }
    ```
- `POST /api/projects/{name}/apks/remove`
  - Body: `{ "relPaths": string[], "backup": boolean }`
  - Response: `{ "removed": number, "backupCount": number }`
- `POST /api/projects/{name}/apks/restore`
  - Body: `{ "relPaths"?: string[] }` (omit to restore all)
  - Response: `{ "restored": number, "backupCount": number }`

## 6. Standalone Utilities Workbench

- `POST /api/tools/inspect-file`
  - Body: `{ "path": string }`
  - Response: `{ "path": string, "fileName": string, "sizeBytes": number, "format": string, "sha256"?: string, "details": [{ "key": string, "value": string }] }`
- `POST /api/tools/byte-calc`
  - Body: `{ "value": string, "unit": "B" | "KB" | "MB" | "GB" | "KiB" | "MiB" | "GiB" | "sectors512" | "blocks4k" }`
  - Response: `{ "bytes": number, "aligned4k": number, "aligned1m": number, "hex": string, "formatted": [{ "unit": string, "value": string }] }`
- `POST /api/tools/merge-sparse`
  - Body: `{ "inputPaths": string[], "outputPath": string, "deleteSource"?: boolean }` -> `{ "jobId": string }`
- `POST /api/tools/trim-raw`
  - Body: `{ "inputPath": string, "outputPath"?: string, "alignBytes"?: number }` -> `{ "jobId": string }`
- `POST /api/tools/fstab-edit`
  - Body: `{ "path": string, "mode": "inspect" | "strip_avb" | "strip_encryption", "dryRun": boolean }`
  - Response: `{ "changedLines": number, "preview": string }`
- `POST /api/tools/selinux-audit`
  - Body: `{ "avcLog": string }`
  - Response: `{ "teRules": string, "cilRules": string, "ruleCount": number }`
- `POST /api/tools/te2cil`
  - Body: `{ "teText": string }`
  - Response: `{ "cilText": string }`
- `POST /api/tools/mpk-inspect`
  - Body: `{ "path": string }`
  - Response: `{ "entries": [{ "name": string, "sizeBytes": number, "compressedBytes": number }] }`

## 7. Jobs & Real-Time Event Stream

- `GET /api/jobs`
  - Response: `{ "jobs": JobInfo[] }`
- `POST /api/jobs/{id}/cancel`
  - Response: `{ "ok": true }`
- `WebSocket /ws/events`
  - Server pushes JSON frames:
    - `{ "type": "job_started", "jobId": string, "title": string, "startedAt": string }`
    - `{ "type": "job_progress", "jobId": string, "percent": number | null, "message": string, "step"?: number, "totalSteps"?: number }`
    - `{ "type": "job_log", "jobId": string | null, "level": "info" | "warn" | "error" | "debug", "message": string, "timestamp": string }`
    - `{ "type": "job_finished", "jobId": string, "status": "completed" | "failed" | "canceled", "durationMs": number, "error"?: string }`
    - `{ "type": "workspace_changed", "project": string | null }`
