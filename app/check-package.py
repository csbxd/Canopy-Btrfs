#!/usr/bin/env python3
"""Reject host-specific paths, stray signing material and unexpected native files."""
from pathlib import Path
import socket
import sys
import zipfile

libs = {"lib/arm64-v8a/libcanopy_" + kind + ".so" for kind in ("kernel", "vault")}
if sys.argv[2:] == ["power"]:
    libs = {"lib/arm64-v8a/libcanopy_power.so"}
elif sys.argv[2:]:
    raise SystemExit("unknown APK variant")
patterns = [
    b"/home/", b"/Users/", b"/root/.cargo/", b"/Documents/Codex/",
    b"BEGIN PRIVATE KEY", b"BEGIN RSA PRIVATE KEY", b"BEGIN EC PRIVATE KEY",
    str(Path(__file__).resolve().parent).encode(),
    ("@" + socket.gethostname() + ")").encode(),
]
if len(str(Path.home())) > 5:
    patterns.append((str(Path.home()) + "/").encode())
with zipfile.ZipFile(sys.argv[1]) as archive:
    if {n for n in archive.namelist() if n.startswith("lib/")} != libs:
        raise SystemExit("Unexpected native library list")
    for name in archive.namelist():
        if name.lower().endswith((".pem", ".pk8", ".p12", ".key", ".img", ".jks", ".keystore")):
            raise SystemExit("Unexpected private build input")
        data = archive.read(name)
        if any(p in data for p in patterns):
            raise SystemExit(f"Unmapped local build metadata or sensitive input in {name}")
        if name.endswith(("_vault.so", "_power.so")) and b"(canopy@android)" not in data:
            raise SystemExit("Unexpected LKL build identity")
print("APK file list and local metadata checks passed")
