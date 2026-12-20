<div align="center">
  <img src="frontend/public/favicon.svg" alt="Cervine Kitchen" width="84" height="84" />
  <h1>Cervine Kitchen</h1>
  <p>基于 Rust 重写的跨平台 Android ROM 解包、编辑与打包工作台，支持 Windows、macOS、Android 与独立 CLI。</p>
  <p>
    <a href="https://github.com/Ranshen1209/Cervine-Kitchen/actions/workflows/ci.yml"><img src="https://github.com/Ranshen1209/Cervine-Kitchen/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
    <a href="https://github.com/Ranshen1209/Cervine-Kitchen/actions/workflows/release.yml"><img src="https://github.com/Ranshen1209/Cervine-Kitchen/actions/workflows/release.yml/badge.svg" alt="Release" /></a>
    <a href="https://github.com/Ranshen1209/Cervine-Kitchen/releases"><img src="https://img.shields.io/github/v/release/Ranshen1209/Cervine-Kitchen?sort=semver" alt="Latest Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0--or--later-555250" alt="License" /></a>
  </p>
</div>

## 简介

Cervine Kitchen 是 [MIO-KITCHEN-SOURCE](https://github.com/ColdWindScholar/MIO-KITCHEN-SOURCE) 的 Rust 重写版本。所有核心镜像格式、文件系统、压缩编解码与打包管线均以纯 Rust 实现，无 Python 运行时依赖，支持跨平台并发处理、流式进度回报与协作式取消。

- **桌面端（Windows / macOS）**：内嵌零运行时依赖的 TypeScript + Vite 前端，通过原生 WebView（WebView2 / WKWebView）运行为单文件自包含应用，也可通过 `--web` 启动本地浏览器模式。
- **Android 原生端（arm64-v8a）**：基于 Jetpack Compose 与 Miuix 构建，通过 UniFFI 调用同一套纯 Rust 引擎（16 KB 页对齐 `.so`），支持免 Root 本地解包打包、SAF 读写、前台保活通知、桌面小组件、控制中心磁贴与 `DocumentsProvider` 工作区暴露。
- **命令行工具（CLI）**：`cervine-kitchen-cli` 覆盖全部 18 组子命令与 JSON 输出模式，并内置标准输入输出 MCP 服务，适合脚本化与自动化流水线。

## 界面预览

### 桌面端（Windows / macOS）

工作区概览（真实 HyperOS 4 固件工程、设备档案解析、格式存储分布与实时 EROFS 打包进度）：

![桌面端工作区概览](docs/screenshots/desktop-overview.png)

项目与分区管理（深色模式、多项目切换、分区元数据状态与实时日志终端）：

![桌面端项目与分区](docs/screenshots/desktop-projects.png)

打包中心（Super 动态分区合成、镜像格式互转与卡刷包封装）：

![桌面端打包中心](docs/screenshots/desktop-packaging.png)

预装应用管理（已解包分区 APK 扫描、真实图标解析与带备份的批量精简）：

![桌面端应用管理](docs/screenshots/desktop-apks.png)

实用工具（二进制镜像魔数探测、头部元数据解析与 SHA-256 校验）：

![桌面端实用工具](docs/screenshots/desktop-tools.png)

### Android 原生端

<p align="center">
  <img src="docs/screenshots/android-workspace-light.png" alt="Android 工作区浅色" width="205" />
  <img src="docs/screenshots/android-workspace-dark.png" alt="Android 分区列表深色" width="205" />
  <img src="docs/screenshots/android-packaging-dark.png" alt="Android 分区打包深色" width="205" />
  <img src="docs/screenshots/android-tools-probe.png" alt="Android 镜像探测" width="205" />
</p>

## 支持能力

| 类别 | 内置纯 Rust 能力 |
| --- | --- |
| 刷机包与 OTA | CrAU v2 `payload.bin`（含 ZIP 零拷贝直读、Rayon 并行提取、XZ ARM/ARM64 BCJ 与 Zstd 解压）、`sdat2img` / `img2sdat`（v1-v4）、`.new.dat.br`、Fastboot `.tgz` / `.tar.xz` / `.tar.bz2` |
| 动态分区与存储 | Android Sparse 编解码与分段合并、AOSP `liblp` `super.img` 检查/解包/流式直出打包（A-only / A/B / Virtual A/B）、`dynamic_partitions_op_list`、UEFI GPT（512B / 4096B / UFS 备份表） |
| 文件系统 | EROFS 检查/提取/打包（None / LZ4 / LZ4HC 1-12 / Deflate / Zstd）、EXT2/3/4 检查/提取/打包/离线扩缩容、F2FS 检查/提取、`fs_config` 与 `file_contexts` 自动修补 |
| 引导与媒体 | Android Boot v0-v4、Vendor Boot v3-v4（MTK 头 / 多 ramdisk 表 / `bootconfig`）、SVR4 CPIO（`newc` / `crc`）、DTBO、小米/联发科 Logo、APK `AXML` / `resources.arsc` / 图标提取 |
| OEM 容器与工具 | 华为 `UPDATE.APP`、展锐 `.pac`、LG `.kdz` / `.dz`、Nokia `.nb0`、全志 `IMAGEWTY`、Amlogic、RomFS、Rockchip `RSCE` / `RKFW` / `RKAF`、MPK、高通 `rawprogram` 合并、Raw 尾零裁剪、`fstab` 清理、`vbmeta` 标志读写、SELinux AVC 转 TE/CIL |

## 仓库结构

| 目录 | 说明 |
| --- | --- |
| `crates/ck-common` | 错误体系、进度与取消抽象、格式探测、流式压缩、权限配置与路径安全 |
| `crates/ck-storage` | Android Sparse、`super.img`（`liblp`）、`op_list` 与 GPT 读写 |
| `crates/ck-ota` | `payload.bin`、`RangeSet` 与 `sdat` / Brotli 双向转换 |
| `crates/ck-fs` | EROFS、EXT2/3/4、F2FS 与 `fs_config` / `file_contexts` 同步 |
| `crates/ck-media` | Boot / Vendor Boot、CPIO、DTBO、Logo 与 APK 解析 |
| `crates/ck-oem` | 各厂商固件容器、ROM 实用工具与可选外部工具链调度 |
| `crates/ck-engine` | 项目工作区、`build.prop` 合并、异步任务编排与内置 MCP 服务 |
| `crates/ck-cli` | 独立命令行工具 `cervine-kitchen-cli` |
| `crates/ck-desktop` | Axum API / WebSocket 服务与 Windows / macOS 原生桌面壳 |
| `crates/ck-android-ffi` | 基于 UniFFI 0.29 的 Android `arm64-v8a` 桥接动态库 |
| `frontend/` | 桌面端统一 TypeScript + Vite 前端（零运行时依赖） |
| `android/` | Android 原生客户端（Jetpack Compose + Miuix） |
| `scripts/` | macOS 打包、Android NDK 交叉编译与图标生成脚本 |

## 下载与安装

Windows（x64）、macOS（arm64）与 Android（arm64-v8a）预构建安装包由 GitHub Actions 自动构建并发布至 [Releases](https://github.com/Ranshen1209/Cervine-Kitchen/releases)：

- **Windows**：下载 `Cervine-Kitchen-Windows-x64-v*.zip`，解压后直接运行 `cervine-kitchen.exe` 或 `cervine-kitchen-cli.exe`。
- **macOS**：下载 `Cervine-Kitchen-macOS-arm64-v*.dmg`（或 `.zip`）拖入应用程序目录。因使用 ad-hoc 签名，首次启动如遇系统提示可执行 `xattr -dr com.apple.quarantine "/Applications/Cervine Kitchen.app"`。
- **Android**：下载 `Cervine-Kitchen-Android-arm64-v*.apk` 直接安装（要求 Android 12+ / arm64-v8a，无需 Root）。

## 从源码构建

### 环境要求

- Rust stable（编译 Android 需额外安装 `rustup target add aarch64-linux-android`）
- Node.js 22+（构建桌面端前端）
- JDK 21 与 Android NDK（构建 Android 端）

### 前端与测试

```bash
cd frontend
npm ci
npm test
npm run build
```

### Rust 工作区检查与测试

```bash
cargo test --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
```

### Windows 桌面端与 CLI

```powershell
cargo build --release --features ck-desktop/embed-ui -p ck-desktop -p ck-cli
```

产物位于 `target/release/cervine-kitchen.exe` 与 `target/release/cervine-kitchen-cli.exe`。桌面端默认启动原生窗口，传入 `--web --listen 127.0.0.1:17880` 可切为浏览器模式。

### macOS 打包（`.app` / `.dmg` / `.zip`）

完成 `frontend` 构建后执行：

```bash
python3 scripts/package_macos.py --arch arm64
```

产物输出至 `dist/macos/`，包含 `Cervine Kitchen.app`、`.dmg` 与 `.zip`。

### Android 原生端（`arm64-v8a`）

```bash
python3 scripts/build_android_ffi.py
cd android
./gradlew :app:testDebugUnitTest :app:assembleRelease
```

可选通过环境变量 `KEYSTORE_FILE_PATH`、`KEYSTORE_PASSWORD`、`KEY_ALIAS`、`KEY_PASSWORD`（或在 GitHub 仓库配置对应的 `ANDROID_KEYSTORE_*` Secrets）启用正式发布签名；未配置时自动回退为调试签名。

### CLI 常用示例

```bash
cervine-kitchen-cli inspect vendor_boot.img --sha256
cervine-kitchen-cli payload inspect ota_full.zip
cervine-kitchen-cli payload unpack ota_full.zip ./out --partitions boot,vendor_boot,init_boot
cervine-kitchen-cli project --work-root ./work unpack MyRom --partitions system,vendor
cervine-kitchen-cli project --work-root ./work pack MyRom --partitions vendor --target-fs erofs --erofs-compression lz4hc
```

## 致谢

- **[MIO-KITCHEN-SOURCE](https://github.com/ColdWindScholar/MIO-KITCHEN-SOURCE)**（[ColdWindScholar](https://github.com/ColdWindScholar)）：本项目的直接上游参考与设计蓝本。Cervine Kitchen 延续了 MIO Kitchen 的核心 ROM 解包、打包、格式转换与工作区理念，在此基础上以纯 Rust 与跨平台原生界面完成了完整重写。
- 感谢 [Miuix](https://github.com/compose-miuix-ui/miuix)、[UniFFI](https://github.com/mozilla/uniffi-rs)、[wry](https://github.com/tauri-apps/wry) / [tao](https://github.com/tauri-apps/tao) 以及开源 Rust 与 Android 社区提供的基础组件支持。

## 开源协议

本项目遵循上游许可协议，使用 [GNU Affero General Public License v3.0 或更高版本（AGPL-3.0-or-later）](LICENSE) 开源。
