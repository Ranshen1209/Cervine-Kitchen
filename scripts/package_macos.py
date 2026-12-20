#!/usr/bin/env python3
"""Assemble a macOS .app bundle, .dmg installer, and .zip archive for Cervine Kitchen.

Packages the unified single-binary Rust + WKWebView desktop application
(`cervine-kitchen`, built with `--features embed-ui`) alongside the standalone
headless CLI (`cervine-kitchen-cli`).

Zero external Python dependencies (uses Python 3 standard library + macOS built-in
`sips`, `iconutil`, `codesign`, `hdiutil`, and `ditto`).
"""

from __future__ import annotations

import argparse
import json
import os
import platform
import plistlib
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

APP_DISPLAY_NAME = "Cervine Kitchen"
APP_BUNDLE_NAME = f"{APP_DISPLAY_NAME}.app"
BUNDLE_IDENTIFIER = "dev.cervine.kitchen"
DESKTOP_BIN = "cervine-kitchen"
CLI_BIN = "cervine-kitchen-cli"
MIN_MACOS_VERSION = "13.0"

# Apple iconset specification: (filename, pixel_size)
ICONSET_SPECS: tuple[tuple[str, int], ...] = (
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
)


def repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def read_workspace_version(root: Path) -> str:
    cargo_toml = root / "Cargo.toml"
    text = cargo_toml.read_text(encoding="utf-8")
    in_workspace_pkg = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("["):
            in_workspace_pkg = stripped == "[workspace.package]"
            continue
        if in_workspace_pkg:
            match = re.match(r'^version\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    return "0.3.1"


def normalize_arch(raw_arch: str) -> str:
    mapping = {
        "aarch64": "arm64",
        "arm64": "arm64",
        "x86_64": "x86_64",
        "amd64": "x86_64",
        "universal": "universal",
        "universal2": "universal",
    }
    return mapping.get(raw_arch.lower(), raw_arch)


def infer_arch(target: str | None, arch_override: str | None) -> str:
    if arch_override:
        return normalize_arch(arch_override)
    if target:
        return normalize_arch(target.split("-", 1)[0])
    return normalize_arch(platform.machine())


def run_cmd(cmd: list[str], cwd: Path | None = None) -> None:
    print("+", " ".join(cmd), flush=True)
    subprocess.run(cmd, cwd=str(cwd) if cwd else None, check=True)


def require_tool(name: str) -> None:
    if shutil.which(name) is None:
        raise RuntimeError(f"Required macOS tool '{name}' was not found on PATH.")


def cargo_target_dir(root: Path) -> Path:
    require_tool("cargo")
    output = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=str(root),
        encoding="utf-8",
    )
    return Path(json.loads(output)["target_directory"])


def resolve_release_bin_dir(root: Path, target: str | None) -> Path:
    target_dir = cargo_target_dir(root)
    if target:
        return target_dir / target / "release"
    return target_dir / "release"


def build_rust_binaries(
    root: Path,
    target: str | None,
    embed_ui: bool,
) -> Path:
    require_tool("cargo")

    desktop_cmd = ["cargo", "build", "--release", "-p", "ck-desktop"]
    if embed_ui:
        frontend_dist = root / "frontend" / "dist"
        if not (frontend_dist / "index.html").is_file():
            raise RuntimeError(
                f"Cannot build with --features embed-ui because {frontend_dist / 'index.html'} "
                "does not exist. Run `npm run build` inside frontend/ first or pass --no-embed-ui."
            )
        desktop_cmd.extend(["--features", "embed-ui"])

    cli_cmd = ["cargo", "build", "--release", "-p", "ck-cli"]

    if target:
        desktop_cmd.extend(["--target", target])
        cli_cmd.extend(["--target", target])

    run_cmd(desktop_cmd, cwd=root)
    run_cmd(cli_cmd, cwd=root)

    return resolve_release_bin_dir(root, target)


def generate_icns(icon_png: Path, out_icns: Path) -> None:
    require_tool("sips")
    require_tool("iconutil")

    if not icon_png.is_file():
        raise FileNotFoundError(f"Source icon PNG not found: {icon_png}")

    with tempfile.TemporaryDirectory(prefix="ck-iconset-") as tmp_dir:
        iconset_dir = Path(tmp_dir) / "AppIcon.iconset"
        iconset_dir.mkdir(parents=True, exist_ok=True)

        for filename, size in ICONSET_SPECS:
            dst = iconset_dir / filename
            if size == 1024:
                shutil.copy2(icon_png, dst)
            else:
                run_cmd(
                    [
                        "sips",
                        "-z",
                        str(size),
                        str(size),
                        str(icon_png),
                        "--out",
                        str(dst),
                    ]
                )

        out_icns.parent.mkdir(parents=True, exist_ok=True)
        run_cmd(["iconutil", "-c", "icns", str(iconset_dir), "-o", str(out_icns)])


def write_info_plist(plist_path: Path, version: str) -> None:
    info = {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleDisplayName": APP_DISPLAY_NAME,
        "CFBundleExecutable": DESKTOP_BIN,
        "CFBundleIconFile": "AppIcon",
        "CFBundleIdentifier": BUNDLE_IDENTIFIER,
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": APP_DISPLAY_NAME,
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSApplicationCategoryType": "public.app-category.developer-tools",
        "LSMinimumSystemVersion": MIN_MACOS_VERSION,
        "NSHighResolutionCapable": True,
        "NSSupportsAutomaticGraphicsSwitching": True,
    }
    plist_path.parent.mkdir(parents=True, exist_ok=True)
    with plist_path.open("wb") as fh:
        plistlib.dump(info, fh, fmt=plistlib.FMT_XML, sort_keys=True)


def install_executable(src: Path, dst: Path) -> None:
    if not src.is_file():
        raise FileNotFoundError(f"Expected compiled binary not found: {src}")
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)
    mode = dst.stat().st_mode
    dst.chmod(mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def assemble_app_bundle(
    root: Path,
    bin_dir: Path,
    output_dir: Path,
    version: str,
    copy_web_assets: bool,
) -> Path:
    app_dir = output_dir / APP_BUNDLE_NAME
    if app_dir.exists():
        shutil.rmtree(app_dir)

    contents_dir = app_dir / "Contents"
    macos_dir = contents_dir / "MacOS"
    resources_dir = contents_dir / "Resources"
    macos_dir.mkdir(parents=True, exist_ok=True)
    resources_dir.mkdir(parents=True, exist_ok=True)

    write_info_plist(contents_dir / "Info.plist", version=version)
    install_executable(bin_dir / DESKTOP_BIN, macos_dir / DESKTOP_BIN)
    install_executable(bin_dir / CLI_BIN, macos_dir / CLI_BIN)

    icon_src = root / "crates" / "ck-desktop" / "assets" / "icon_1024.png"
    generate_icns(icon_src, resources_dir / "AppIcon.icns")

    if copy_web_assets:
        frontend_dist = root / "frontend" / "dist"
        if frontend_dist.is_dir():
            shutil.copytree(frontend_dist, resources_dir / "web")
        else:
            print(
                f"Warning: {frontend_dist} does not exist; skipping Resources/web copy.",
                file=sys.stderr,
            )

    return app_dir


def codesign_app(app_dir: Path, identity: str) -> None:
    require_tool("codesign")
    run_cmd(["codesign", "--force", "--deep", "--sign", identity, str(app_dir)])
    run_cmd(["codesign", "--verify", "--deep", "--strict", str(app_dir)])


def create_dmg(app_dir: Path, dmg_path: Path) -> None:
    require_tool("hdiutil")
    dmg_path.parent.mkdir(parents=True, exist_ok=True)
    if dmg_path.exists():
        dmg_path.unlink()

    with tempfile.TemporaryDirectory(prefix="ck-dmg-stage-") as stage_root:
        stage_dir = Path(stage_root)
        staged_app = stage_dir / app_dir.name
        shutil.copytree(app_dir, staged_app, symlinks=True)
        os.symlink("/Applications", stage_dir / "Applications")

        run_cmd(
            [
                "hdiutil",
                "create",
                "-volname",
                APP_DISPLAY_NAME,
                "-srcfolder",
                str(stage_dir),
                "-ov",
                "-format",
                "UDZO",
                str(dmg_path),
            ]
        )


def create_zip(app_dir: Path, zip_path: Path) -> None:
    zip_path.parent.mkdir(parents=True, exist_ok=True)
    if zip_path.exists():
        zip_path.unlink()

    if shutil.which("ditto") is not None:
        run_cmd(
            [
                "ditto",
                "-c",
                "-k",
                "--sequesterRsrc",
                "--keepParent",
                str(app_dir),
                str(zip_path),
            ]
        )
        return

    with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for path in sorted(app_dir.rglob("*")):
            arcname = path.relative_to(app_dir.parent)
            if path.is_dir():
                continue
            zf.write(path, arcname)


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Package Cervine Kitchen into a macOS .app bundle, .dmg installer, and .zip archive."
    )
    parser.add_argument(
        "--target",
        help="Optional Rust target triple (e.g. aarch64-apple-darwin, x86_64-apple-darwin).",
    )
    parser.add_argument(
        "--arch",
        help="Override architecture label used in artifact filenames (e.g. arm64, x86_64, universal).",
    )
    parser.add_argument(
        "--version",
        help="Override CFBundleShortVersionString / CFBundleVersion (defaults to Cargo.toml workspace version).",
    )
    parser.add_argument(
        "--bin-dir",
        type=Path,
        help="Directory containing pre-built Rust cervine-kitchen and cervine-kitchen-cli binaries.",
    )
    parser.add_argument(
        "--output-dir",
        type=Path,
        default=None,
        help="Output directory for .app, .dmg, and .zip artifacts (default: dist/macos).",
    )
    parser.add_argument(
        "--skip-build",
        action="store_true",
        help="Skip running cargo builds and package existing binaries.",
    )
    parser.add_argument(
        "--no-embed-ui",
        action="store_true",
        help="Build ck-desktop without --features embed-ui and copy frontend/dist into Resources/web.",
    )
    parser.add_argument(
        "--sign-identity",
        default="-",
        help="Codesign signing identity (default: '-' for ad-hoc signing).",
    )
    parser.add_argument(
        "--skip-sign",
        action="store_true",
        help="Skip running codesign on the assembled .app bundle.",
    )
    parser.add_argument(
        "--skip-dmg",
        action="store_true",
        help="Skip creating the .dmg disk image and only output the .app bundle and .zip archive.",
    )
    parser.add_argument(
        "--no-zip",
        action="store_true",
        help="Skip creating the .zip archive when .dmg creation succeeds.",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)

    if platform.system() != "Darwin":
        print(
            "Error: scripts/package_macos.py must be run on macOS (requires sips, iconutil, codesign, and hdiutil).",
            file=sys.stderr,
        )
        return 1

    root = repo_root()
    version = args.version or read_workspace_version(root)
    arch = infer_arch(args.target, args.arch)
    output_dir = (args.output_dir or (root / "dist" / "macos")).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)

    embed_ui = not args.no_embed_ui

    if args.bin_dir is not None:
        bin_dir = args.bin_dir.resolve()
    elif args.skip_build:
        bin_dir = resolve_release_bin_dir(root, args.target)
    else:
        bin_dir = build_rust_binaries(
            root=root,
            target=args.target,
            embed_ui=embed_ui,
        )

    print(
        f"Assembling {APP_BUNDLE_NAME} v{version} ({arch}, embed_ui={embed_ui}) from {bin_dir}..."
    )
    app_dir = assemble_app_bundle(
        root=root,
        bin_dir=bin_dir,
        output_dir=output_dir,
        version=version,
        copy_web_assets=args.no_embed_ui,
    )

    if not args.skip_sign:
        codesign_app(app_dir, args.sign_identity)

    dmg_path = output_dir / f"Cervine-Kitchen-macOS-{arch}.dmg"
    zip_path = output_dir / f"Cervine-Kitchen-macOS-{arch}.zip"

    dmg_created = False
    if not args.skip_dmg:
        try:
            create_dmg(app_dir, dmg_path)
            dmg_created = True
        except (RuntimeError, subprocess.CalledProcessError) as err:
            print(
                f"Warning: hdiutil DMG creation failed ({err}); falling back to .zip archive.",
                file=sys.stderr,
            )

    zip_created = False
    if (not args.no_zip) or (not dmg_created):
        create_zip(app_dir, zip_path)
        zip_created = True

    print("\nmacOS packaging complete:")
    print(f"  App bundle : {app_dir}")
    if dmg_created:
        print(f"  DMG image  : {dmg_path}")
    if zip_created:
        print(f"  ZIP archive: {zip_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
