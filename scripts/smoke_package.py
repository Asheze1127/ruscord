"""Check the generated desktop package, then run its extracted app offline."""

import argparse
import os
from pathlib import Path, PurePosixPath
import stat
import struct
import subprocess
import sys
import tempfile
from zipfile import ZipFile

APP = PurePosixPath("Pico Voice.app/Contents")
MAC_EXE = APP / "MacOS/Pico Voice"
WINDOWS_EXE = PurePosixPath("PicoVoice.exe")
REQUIRED = {
    "darwin": {
        MAC_EXE, APP / "Info.plist", APP / "_CodeSignature/CodeResources",
        APP / "Frameworks/PicoScreen.dylib", APP / "Frameworks/libopus.0.dylib",
        APP / "Frameworks/libdatachannel.dylib", APP / "Resources/opus-LICENSE.txt",
        APP / "Resources/datachannel-LICENSE.txt",
    },
    "win32": {
        WINDOWS_EXE, PurePosixPath("opus.dll"), PurePosixPath("datachannel.dll"),
        PurePosixPath("LICENSE-opus.txt"), PurePosixPath("LICENSE-datachannel.txt"),
    },
}


def check(archive, platform):
    files = {}
    seen = set()
    for member in archive.infolist():
        raw = member.orig_filename.removesuffix("/")
        parts = raw.split("/")
        key = raw.casefold()
        mode = member.external_attr >> 16
        if (not raw or "\\" in raw or ":" in raw or key in seen
                or any(not p or p in (".", "..") or p.endswith((".", " ")) for p in parts)
                or stat.S_IFMT(mode) not in (0, stat.S_IFREG, stat.S_IFDIR)):
            raise ValueError(f"unexpected archive entry: {member.filename!r}")
        seen.add(key)
        if not member.is_dir():
            path = PurePosixPath(raw)
            if not member.file_size:
                raise ValueError(f"empty package file: {path}")
            if platform == "win32":
                if len(parts) != 1 or path.suffix.casefold() not in (".exe", ".dll", ".txt"):
                    raise ValueError(f"unexpected Windows package file: {path}")
            elif parts[0] not in ("Pico Voice.app", "__MACOSX"):
                raise ValueError(f"unexpected macOS package file: {path}")
            files[path] = member
    missing = REQUIRED[platform] - files.keys()
    if missing:
        raise ValueError("missing package files: " + ", ".join(map(str, sorted(missing))))
    if platform == "darwin" and not (files[MAC_EXE].external_attr >> 16) & stat.S_IXUSR:
        raise ValueError("archived macOS executable has no execute bit")
    bad = archive.testzip()
    if bad:
        raise ValueError(f"checksum failed in {bad!r}")


def verify_x64(binary):
    with binary.open("rb") as stream:
        header = stream.read(64)
        if len(header) != 64 or not header.startswith(b"MZ"):
            raise ValueError(f"bad DOS executable header: {binary.name}")
        pe_offset = struct.unpack_from("<I", header, 60)[0]
        stream.seek(pe_offset)
        machine = stream.read(6)
        if machine != b"PE\x00\x00\x64\x86":
            raise ValueError(f"not an x64 PE binary: {binary.name}")


def smoke(path):
    platform = sys.platform
    if platform not in REQUIRED:
        raise ValueError("run the smoke on macOS arm64 or Windows x64")
    with ZipFile(path) as archive, tempfile.TemporaryDirectory(prefix="pico-package-") as temp:
        check(archive, platform)
        root = Path(temp)
        env = os.environ.copy()
        if platform == "darwin":
            # Native unpacking preserves bundle permissions and Apple metadata.
            subprocess.run(["/usr/bin/ditto", "-x", "-k", str(path.resolve()), temp],
                           check=True, timeout=30)
            app = root / "Pico Voice.app"
            subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", str(app)],
                           check=True, timeout=30)
            executable = root / MAC_EXE
            for binary in (executable, *(root / APP / "Frameworks").glob("*.dylib")):
                architectures = subprocess.check_output(
                    ["/usr/bin/lipo", "-archs", str(binary)], text=True, timeout=15
                )
                if architectures.split() != ["arm64"]:
                    raise ValueError(f"not an arm64 Mach-O binary: {binary.name}")
            argument = "--smoke-test"
            env = {key: value for key, value in env.items() if not key.startswith("DYLD_")}
        else:
            archive.extractall(root)
            executable = root / WINDOWS_EXE
            for binary in (executable, *(p for p in root.iterdir() if p.suffix.casefold() == ".dll")):
                verify_x64(binary)
            argument = "--smoke"
            # Do not let the .local/native Rust-test PATH mask missing package DLLs.
            env["PATH"] = str(Path(env["SystemRoot"]) / "System32")
        subprocess.run([str(executable), argument], cwd=root, env=env, check=True, timeout=30)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    smoke(args.archive)
    print(f"Extracted package smoke passed: {args.archive.name}")


if __name__ == "__main__":
    main()
