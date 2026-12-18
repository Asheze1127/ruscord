#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
mkdir -p target/mac-cache
swiftc -module-cache-path target/mac-cache -target arm64-apple-macosx14.0 \
  apps/macos/Tests/main.swift apps/macos/Video/AVC.swift apps/macos/Sources/Registration.swift \
  -o target/mac-test
target/mac-test
