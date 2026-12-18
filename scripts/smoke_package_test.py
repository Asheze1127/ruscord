import io
import stat
import struct
import tempfile
from pathlib import Path
import unittest
from zipfile import ZipFile, ZipInfo

from smoke_package import MAC_EXE, REQUIRED, check, verify_x64


def fixture(platform, omit=None, extra=None, executable=True):
    contents = io.BytesIO()
    with ZipFile(contents, "w") as archive:
        for name in sorted(REQUIRED[platform]):
            if name == omit:
                continue
            member = ZipInfo(str(name))
            member.create_system = 3
            member.external_attr = (stat.S_IFREG | (0o755 if name == MAC_EXE and executable else 0o644)) << 16
            archive.writestr(member, "dummy")
        if extra:
            member = ZipInfo(extra)
            member.filename = extra
            archive.writestr(member, "dummy")
    return ZipFile(contents)


class PackageCheck(unittest.TestCase):
    def test_expected_platform_layout(self):
        for platform in REQUIRED:
            with fixture(platform) as archive:
                check(archive, platform)

    def test_missing_native_dependencies(self):
        for platform in REQUIRED:
            dep = next(p for p in REQUIRED[platform] if "datachannel." in p.name)
            with fixture(platform, omit=dep) as archive, self.assertRaisesRegex(ValueError, "missing package"):
                check(archive, platform)

    def test_executable_bit_must_survive(self):
        with fixture("darwin", executable=False) as archive, self.assertRaisesRegex(ValueError, "execute bit"):
            check(archive, "darwin")

    def test_ambiguous_paths_rejected(self):
        for path in ("../foo.dll", "foo\\bar.dll", "/foo.dll", "C:foo.dll", "PICOVOICE.EXE"):
            with self.subTest(path=path), fixture("win32", extra=path) as archive:
                with self.assertRaisesRegex(ValueError, "unexpected archive entry"):
                    check(archive, "win32")

    def test_windows_architecture(self):
        with tempfile.TemporaryDirectory() as temp:
            binary = Path(temp) / "test.dll"
            prefix = b"MZ" + bytes(58) + struct.pack("<I", 64) + b"PE\x00\x00"
            binary.write_bytes(prefix + struct.pack("<H", 0x8664))
            verify_x64(binary)
            for value in (0x014C, 0xAA64):
                binary.write_bytes(prefix + struct.pack("<H", value))
                with self.assertRaisesRegex(ValueError, "not an x64 PE binary"):
                    verify_x64(binary)
