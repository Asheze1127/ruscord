import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import deps


class SupplyChain(unittest.TestCase):
    def test_reject_moved_tag_before_submodules(self):
        with patch("deps.run") as run, patch("deps.output", return_value="0" * 40):
            with self.assertRaises(ValueError):
                deps.checkout("opus", Path("example"))
            self.assertEqual(run.call_count, 1)

    def test_licenses(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            with self.assertRaises(ValueError):
                deps.license_text(root)
            (root / "LICENSE").write_text("licence")
            self.assertIn("licence", deps.license_text(root))
            with self.assertRaises(ValueError):
                deps.check_spdx("unknown")
            deps.check_spdx("MIT OR Apache-2.0")

    def test_pins(self):
        for owner, tag, sha in deps.PINS.values():
            self.assertRegex(sha, r"^[0-9a-f]{40}$")
            self.assertRegex(owner, r"^[a-zA-Z0-9-]+/[a-zA-Z0-9-]+$")
            self.assertRegex(tag, r"^[a-zA-Z0-9.-]+$")

    def test_native_build_contract(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp)
            out = src / "out"
            for name in deps.PINS:
                for sub in ["", *deps.SUBMODULES.get(name, [])]:
                    path = src / name / sub
                    path.mkdir(parents=True)
                    (path / "LICENSE").write_text("notice")
            for file in (
                "lib/libopus.0.dylib",
                "lib/libdatachannel.dylib",
                "lib/opus.lib",
                "lib/datachannel.lib",
                "bin/opus.dll",
                "bin/datachannel.dll",
            ):
                path = out / file
                path.parent.mkdir(exist_ok=True, parents=True)
                path.touch()
            fixtures = {
                "workspace_members": ["ours"],
                "packages": [
                    {"id": "ours"},
                    {
                        "id": "their",
                        "name": "their",
                        "license": "MIT",
                        "version": "1",
                        "manifest_path": str(src / "tls" / "Cargo.toml"),
                    },
                ],
            }
            import json

            def inspect(*args):
                if args[0] == "cargo":
                    return json.dumps(fixtures)
                return deps.PINS[args[2].name][2]

            with patch("deps.run") as calls, patch("deps.output", side_effect=inspect):
                deps.build(out, src, "test")
                self.assertIn("MBEDTLS_SSL_DTLS_SRTP", str(calls.call_args_list))
                self.assertIn("-DNO_MEDIA=OFF", str(calls.call_args_list))
                self.assertIn("their 1", (out / "licenses/rtc.txt").read_text())
                self.assertIn("deps/libjuice", (out / "licenses/rtc.txt").read_text())
