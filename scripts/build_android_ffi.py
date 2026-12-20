"""Build the arm64 Android bridge and generate Kotlin from the same link output."""

from __future__ import annotations

import json
import os
import platform
import re
import shlex
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAIN = ROOT / "android/app/src/main"
TARGET = "aarch64-linux-android"
API = 31
LIB = "libck_android_ffi.so"
DEST = MAIN / "jniLibs/arm64-v8a" / LIB
KOTLIN = MAIN / "java/uniffi/ck_android_ffi/ck_android_ffi.kt"
TARGET_RUSTFLAGS_ENV = "CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS"
PAGE_SIZE_RUSTFLAGS = ("-C", "link-arg=-Wl,-z,max-page-size=16384")


def find_toolchain() -> Path:
    host = {"Windows": "windows", "Darwin": "darwin", "Linux": "linux"}[platform.system()]
    candidates = [
        Path(os.environ[key])
        for key in ("ANDROID_NDK_HOME", "ANDROID_NDK_ROOT")
        if os.environ.get(key)
    ]
    sdks = [Path(os.environ[key]) for key in ("ANDROID_HOME", "ANDROID_SDK_ROOT") if os.environ.get(key)]
    if os.environ.get("LOCALAPPDATA"):
        sdks.append(Path(os.environ["LOCALAPPDATA"]) / "Android/Sdk")
    sdks.extend([Path.home() / "Library/Android/sdk", Path.home() / "Android/Sdk"])
    for sdk in sdks:
        candidates.extend(sorted(
            (sdk / "ndk").glob("*"),
            key=lambda p: tuple(map(int, re.findall(r"\d+", p.name))),
            reverse=True,
        ))
    for ndk in candidates:
        folder = ndk / "toolchains/llvm/prebuilt" / f"{host}-x86_64/bin"
        if (folder / compiler("clang")).is_file():
            return folder.resolve()
    raise SystemExit(f"Android NDK with {compiler('clang')} not found. Set ANDROID_NDK_HOME.")


def compiler(name: str) -> str:
    return f"{TARGET}{API}-{name}" + (".cmd" if os.name == "nt" else "")


def tool(folder: Path, name: str) -> str:
    path = folder / ("llvm-" + name + (".exe" if os.name == "nt" else ""))
    if not path.is_file():
        raise SystemExit(f"Missing NDK tool: {path}")
    return str(path)


def verify_loads(headers: str) -> None:
    # llvm-readelf -W prints one line per segment. Fail closed on missing headers.
    loads = [line.split() for line in headers.splitlines() if line.strip().startswith("LOAD ")]
    if not loads:
        raise SystemExit("No ELF LOAD segments found")
    for row in loads:
        align = int(row[-1], 0)
        offset, vaddr = int(row[1], 0), int(row[2], 0)
        if align < 0x4000 or align & (align - 1) or (vaddr - offset) % align:
            raise SystemExit(f"ELF LOAD is not 16 KB aligned: {' '.join(row)}")
        print(f"LOAD offset={offset:#x} vaddr={vaddr:#x} align={align:#x}", flush=True)


def build_encoded_rustflags(env: dict[str, str]) -> str:
    # Follow Cargo rustflags precedence while preserving \x1f token boundaries
    # (so arguments containing spaces, such as "C:/Library Name/sdk", stay intact).
    encoded = env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    rustflags = env.pop("RUSTFLAGS", None)
    target_flags = env.pop(TARGET_RUSTFLAGS_ENV, None)
    build_flags = env.pop("CARGO_BUILD_RUSTFLAGS", None)

    if encoded is not None:
        tokens = encoded.split("\x1f") if encoded else []
    elif rustflags is not None:
        tokens = shlex.split(rustflags)
    else:
        tokens = shlex.split(target_flags) if target_flags else []
        if not tokens and build_flags:
            tokens = shlex.split(build_flags)

    tokens.extend(PAGE_SIZE_RUSTFLAGS)
    return "\x1f".join(tokens)


def main() -> None:
    folder = find_toolchain()
    print(f"NDK toolchain: {folder}", flush=True)
    env = os.environ.copy()
    encoded_rustflags = build_encoded_rustflags(env)
    cc = str(folder / compiler("clang"))
    env.update({
        # UniFFI 0.29 reads ELF .symtab. Strip only the copy packaged in the APK.
        "CARGO_PROFILE_RELEASE_STRIP": "none",
        "CC_aarch64_linux_android": cc,
        "CXX_aarch64_linux_android": str(folder / compiler("clang++")),
        "AR_aarch64_linux_android": tool(folder, "ar"),
        "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER": cc,
        # With --target, CARGO_ENCODED_RUSTFLAGS applies only to the target build
        # and takes top precedence over lower-tier Cargo rustflags settings.
        "CARGO_ENCODED_RUSTFLAGS": encoded_rustflags,
    })
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"], cwd=ROOT
    )
    source = Path(json.loads(metadata)["target_directory"]) / TARGET / "release" / LIB
    subprocess.run(
        ["cargo", "build", "--release", "--target", TARGET, "-p", "ck-android-ffi", "--lib"],
        cwd=ROOT, env=env, check=True,
    )
    DEST.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run([tool(folder, "strip"), "--strip-unneeded", "-o", DEST, source], check=True)
    headers = subprocess.check_output([tool(folder, "readelf"), "-l", "-W", DEST], text=True)
    verify_loads(headers)
    print(f"{DEST} ({DEST.stat().st_size} bytes)", flush=True)
    subprocess.run(
        ["cargo", "run", "-p", "ck-android-ffi", "--bin", "uniffi-bindgen", "--",
         "generate", "--library", source, "--crate", "ck_android_ffi",
         "--language", "kotlin", "--out-dir", MAIN / "java",
         "--no-format", "--metadata-no-deps"],
        cwd=ROOT, check=True,
    )
    if not KOTLIN.is_file() or "class KitchenBridge" not in KOTLIN.read_text(encoding="utf-8"):
        raise SystemExit(f"Missing KitchenBridge bindings: {KOTLIN}")
    print(f"{KOTLIN} ({KOTLIN.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
