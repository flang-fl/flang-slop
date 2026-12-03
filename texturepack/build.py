#!/usr/bin/env python3
"""Zips pack/ into texturepack.zip, the file DiamondFire downloads.

Entries are sorted and timestamped the same way on every build, so the zip
(and its hash) only changes when the pack's files do. Run after changing
anything in pack/, then commit both.
"""
import pathlib
import zipfile

here = pathlib.Path(__file__).resolve().parent
src = here / "pack"
out = here / "texturepack.zip"

with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for path in sorted(p for p in src.rglob("*") if p.is_file()):
        info = zipfile.ZipInfo(path.relative_to(src).as_posix(), date_time=(1980, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o644 << 16
        z.writestr(info, path.read_bytes())
print(f"wrote {out} ({out.stat().st_size} bytes)")
