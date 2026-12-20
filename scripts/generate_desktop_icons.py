#!/usr/bin/env python3
"""Generate Cervine Kitchen desktop raster icons from frontend/public/favicon.svg.

Outputs deterministic RGBA PNGs and a 7-resolution Windows ICO under
crates/ck-desktop/assets/:
  - icon_1024.png (1024x1024 RGBA)
  - icon_256.png  (256x256 RGBA)
  - icon.ico      (16, 24, 32, 48, 64, 128, 256 px PNG-encoded RGBA frames)
"""

from __future__ import annotations

import argparse
import io
import struct
import sys
from pathlib import Path

ICO_SIZES: tuple[int, ...] = (16, 24, 32, 48, 64, 128, 256)
PNG_MAGIC = b"\x89PNG\r\n\x1a\n"


def repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def render_svg_png(svg_text: str, size: int) -> bytes:
    """Render an SVG string into deterministic RGBA PNG bytes at size x size."""
    try:
        import resvg_py
    except ImportError as exc:
        raise RuntimeError(
            "resvg_py is required to render desktop icons from SVG "
            "(install with `pip install resvg-py pillow`)."
        ) from exc

    raw_png = resvg_py.svg_to_bytes(
        svg_string=svg_text,
        width=size,
        height=size,
        skip_system_fonts=True,
        shape_rendering="geometric_precision",
    )
    if not raw_png.startswith(PNG_MAGIC):
        raise RuntimeError(f"resvg_py returned invalid PNG bytes for {size}x{size}")

    try:
        from PIL import Image
    except ImportError:
        return raw_png

    with Image.open(io.BytesIO(raw_png)) as img:
        rgba = img.convert("RGBA")
        if rgba.size != (size, size):
            raise RuntimeError(
                f"Expected rendered PNG {size}x{size}, got {rgba.size[0]}x{rgba.size[1]}"
            )
        buf = io.BytesIO()
        rgba.save(buf, format="PNG", optimize=True)
        return buf.getvalue()


def build_ico(frames: list[tuple[int, bytes]]) -> bytes:
    """Pack PNG-encoded RGBA frames into a standard Windows multi-resolution ICO."""
    header = struct.pack("<HHH", 0, 1, len(frames))
    offset = 6 + 16 * len(frames)
    entries: list[bytes] = []
    payloads: list[bytes] = []

    for size, png_bytes in frames:
        if not png_bytes.startswith(PNG_MAGIC):
            raise ValueError(f"ICO frame {size}x{size} is not a valid PNG")
        dim = 0 if size >= 256 else size
        entries.append(
            struct.pack(
                "<BBBBHHII",
                dim,
                dim,
                0,
                0,
                1,
                32,
                len(png_bytes),
                offset,
            )
        )
        payloads.append(png_bytes)
        offset += len(png_bytes)

    return b"".join([header, *entries, *payloads])


def generate_icons(svg_path: Path, out_dir: Path) -> None:
    if not svg_path.is_file():
        raise FileNotFoundError(f"Source SVG not found: {svg_path}")

    svg_text = svg_path.read_text(encoding="utf-8")
    out_dir.mkdir(parents=True, exist_ok=True)

    icon_1024 = render_svg_png(svg_text, 1024)
    (out_dir / "icon_1024.png").write_bytes(icon_1024)

    ico_frames: list[tuple[int, bytes]] = []
    icon_256 = b""
    for size in ICO_SIZES:
        png_bytes = render_svg_png(svg_text, size)
        ico_frames.append((size, png_bytes))
        if size == 256:
            icon_256 = png_bytes

    (out_dir / "icon_256.png").write_bytes(icon_256)
    (out_dir / "icon.ico").write_bytes(build_ico(ico_frames))


def parse_args(argv: list[str]) -> argparse.Namespace:
    root = repo_root()
    parser = argparse.ArgumentParser(
        description="Generate Cervine Kitchen desktop PNG and ICO assets from favicon.svg."
    )
    parser.add_argument(
        "--svg",
        type=Path,
        default=root / "frontend" / "public" / "favicon.svg",
        help="Path to the source SVG icon (default: frontend/public/favicon.svg).",
    )
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=root / "crates" / "ck-desktop" / "assets",
        help="Output directory for desktop icon assets (default: crates/ck-desktop/assets).",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    generate_icons(args.svg.resolve(), args.out_dir.resolve())
    print(f"Generated desktop icons in {args.out_dir.resolve()} from {args.svg.resolve()}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
