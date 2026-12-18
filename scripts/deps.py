"""Build pinned native dependencies and generate notices for one native desktop."""

import argparse
import json
from pathlib import Path
import platform
import subprocess
import sys
import tempfile

PINS = {
    "opus": ("xiph/opus", "v1.6.1", "22244de5a79bd1d6d623c32e72bf1954b56235be"),
    "tls": ("Mbed-TLS/mbedtls", "mbedtls-3.6.8", "82e69999f91126589a28b70dd75b69fbcabe2711"),
    "rtc": ("paullouisageneau/libdatachannel", "v0.25.0", "af4d275e6a61ba3da7ed83dec8d2edb63f51a2bc"),
}
SUBMODULES = {
    "tls": ["framework"],
    "rtc": ["deps/plog", "deps/usrsctp", "deps/libjuice", "deps/libsrtp"],
}
TARGETS = {("darwin", "arm64"): "aarch64-apple-darwin", ("win32", "amd64"): "x86_64-pc-windows-msvc"}
LICENSES = {
    "MIT",
    "MIT OR Apache-2.0",
    "Apache-2.0 OR MIT",
    "MIT/Apache-2.0",
    "Apache-2.0",
    "(MIT OR Apache-2.0) AND Unicode-3.0",
    "Unlicense OR MIT",
    "BSD-2-Clause OR Apache-2.0 OR MIT",
    "Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT",
}


def run(*args):
    subprocess.run(args, check=True)


def output(*args):
    return subprocess.check_output(args, text=True, encoding="utf-8").strip()


def checkout(name, directory):
    project, tag, sha = PINS[name]
    run(
        "git",
        "-c",
        "core.autocrlf=false",
        "clone",
        "--depth=1",
        "--branch",
        tag,
        "--no-recurse-submodules",
        f"https://github.com/{project}.git",
        directory,
    )
    if output("git", "-C", directory, "rev-parse", "HEAD") != sha:
        raise ValueError(f"tag moved for {project}")
    # Only check out gitlinks from the verified tree, never submodule branch heads.
    if name in SUBMODULES:
        run(
            "git",
            "-C",
            directory,
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "submodule",
            "update",
            "--init",
            "--depth=1",
            "--",
            *SUBMODULES[name],
        )


def cmake(source, prefix, *flags):
    build = source.with_name(source.name + "-build")
    arch = (
        ["-DCMAKE_OSX_ARCHITECTURES=arm64", "-DCMAKE_OSX_DEPLOYMENT_TARGET=14.0"]
        if sys.platform == "darwin"
        else ["-G", "Visual Studio 17 2022", "-A", "x64"]
    )
    run(
        "cmake",
        "-S",
        source,
        "-B",
        build,
        *arch,
        "-DCMAKE_BUILD_TYPE=Release",
        "-DCMAKE_POLICY_VERSION_MINIMUM=3.5",
        f"-DCMAKE_INSTALL_PREFIX={prefix.as_posix()}",
        "-DCMAKE_INSTALL_LIBDIR=lib",
        "-DCMAKE_POSITION_INDEPENDENT_CODE=ON",
        *flags,
    )
    run("cmake", "--build", build, "--config", "Release", "--parallel", "3")
    run("cmake", "--install", build, "--config", "Release")


def license_text(path):
    files = sorted(
        p
        for p in path.iterdir()
        if p.is_file() and p.name.upper().startswith(("LICEN", "COPYING", "UNLICENSE", "NOTICE"))
    )
    if not files:
        raise ValueError(f"no notices in {path.name}")
    return "\n".join(p.read_text(encoding="utf-8") for p in files)


def check_spdx(expression):
    if expression not in LICENSES:
        raise ValueError(f"unreviewed license expression: {expression}")


def cargo_notices(target):
    meta = json.loads(
        output(
            "cargo",
            "metadata",
            "--locked",
            "--all-features",
            "--format-version=1",
            "--filter-platform",
            target,
        )
    )
    for crate in meta["packages"]:
        if crate["id"] in meta["workspace_members"]:
            continue
        check_spdx(crate["license"])
        yield f"{crate['name']} {crate['version']} ({crate['license']})\n" + license_text(
            Path(crate["manifest_path"]).parent
        )


def build(prefix, source, target):
    opus, tls, rtc = (source / k for k in ("opus", "tls", "rtc"))
    for key in PINS:
        checkout(key, source / key)
    notices = [
        f"https://github.com/{repo}/tree/{sha}\n" + license_text(source / key)
        for key, (repo, _, sha) in PINS.items()
        if key != "opus"
    ]
    notices.extend(d + "\n" + license_text(rtc / d) for d in SUBMODULES["rtc"])
    notices.extend(cargo_notices(target))
    cmake(
        opus,
        prefix,
        "-DOPUS_BUILD_SHARED_LIBRARY=ON",
        "-DOPUS_BUILD_TESTING=OFF",
        "-DOPUS_BUILD_PROGRAMS=OFF",
        "-DOPUS_HARDENING=ON",
    )
    # DTLS-SRTP negotiation is off by default in Mbed TLS 3.6.
    run(
        sys.executable,
        tls / "scripts/config.py",
        "-f",
        tls / "include/mbedtls/mbedtls_config.h",
        "set",
        "MBEDTLS_SSL_DTLS_SRTP",
    )
    cmake(
        tls,
        prefix,
        "-DENABLE_PROGRAMS=OFF",
        "-DENABLE_TESTING=OFF",
        "-DMBEDTLS_FATAL_WARNINGS=OFF",
        "-DUSE_SHARED_MBEDTLS_LIBRARY=OFF",
        "-DUSE_STATIC_MBEDTLS_LIBRARY=ON",
    )
    cmake(
        rtc,
        prefix,
        f"-DCMAKE_PREFIX_PATH={prefix.as_posix()}",
        "-DUSE_MBEDTLS=ON",
        "-DBUILD_SHARED_LIBS=ON",
        "-DBUILD_SHARED_DEPS_LIBS=OFF",
        "-DNO_EXAMPLES=ON",
        "-DNO_TESTS=ON",
        "-DNO_MEDIA=OFF",
        "-DNO_WEBSOCKET=ON",
    )
    required = (
        ["lib/libopus.0.dylib", "lib/libdatachannel.dylib"]
        if sys.platform == "darwin"
        else ["lib/opus.lib", "lib/datachannel.lib", "bin/opus.dll", "bin/datachannel.dll"]
    )
    for path in required:
        if not (prefix / path).is_file():
            raise FileNotFoundError(path)
    (prefix / "licenses").mkdir(exist_ok=True)
    (prefix / "licenses/opus.txt").write_text(license_text(opus), encoding="utf-8")
    (prefix / "licenses/rtc.txt").write_text("\n\n".join(notices), encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prefix", type=Path, default=Path(".local/native"))
    parser.add_argument("--audit-rust", action="store_true")
    args = parser.parse_args()
    target = TARGETS[(sys.platform, platform.machine().lower())]
    if f"host: {target}" not in output("rustc", "-vV"):
        raise ValueError("wrong Rust host architecture")
    if args.audit_rust:
        print(f"{len(list(cargo_notices(target)))} dependency notices checked")
        return
    prefix = args.prefix.resolve()
    prefix.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(dir=prefix.parent) as temp:
        build(prefix, Path(temp), target)
    print("Dependencies available in", prefix)


if __name__ == "__main__":
    main()
