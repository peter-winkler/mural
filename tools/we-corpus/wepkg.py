"""Read and write Wallpaper Engine PKGV archives (scene.pkg).

Layout: u32-length-prefixed version string ("PKGV0001"…), u32 file count,
then per file a length-prefixed name, u32 offset and u32 size (offsets are
relative to the end of the table), then the file data.
"""

from __future__ import annotations

import struct
from pathlib import Path


def read_pkg(path: Path) -> tuple[str, dict[str, bytes]]:
    data = Path(path).read_bytes()
    p = 0

    def u32() -> int:
        nonlocal p
        v = struct.unpack_from("<I", data, p)[0]
        p += 4
        return v

    def string() -> str:
        nonlocal p
        n = u32()
        v = data[p:p + n].decode("utf-8", "replace")
        p += n
        return v

    version = string()
    entries = [(string(), u32(), u32()) for _ in range(u32())]
    base = p
    return version, {name: data[base + off: base + off + size] for name, off, size in entries}


def write_pkg(path: Path, version: str, files: dict[str, bytes]) -> None:
    head = bytearray()

    def string(s: str) -> None:
        b = s.encode("utf-8")
        head.extend(struct.pack("<I", len(b)))
        head.extend(b)

    string(version)
    head.extend(struct.pack("<I", len(files)))
    offset, blobs = 0, []
    for name, blob in files.items():
        string(name)
        head.extend(struct.pack("<II", offset, len(blob)))
        offset += len(blob)
        blobs.append(blob)
    Path(path).write_bytes(bytes(head) + b"".join(blobs))
