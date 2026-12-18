# ネイティブビルドと CI

[ci.yml](../.github/workflows/ci.yml) は push・PR・手動実行で起動する。リポジトリの読み取りだけを許可し、デプロイ、公開、配布署名は行わない。クラウドの認証情報は不要。ホスト型ランナーの利用枠・費用は起動前に管理者が確認する。

- [macos-15 arm64 と windows-2025 x64](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) で Rust 1.94.0、Clippy、標準構成と native 構成のテスト、release ビルド、CLI 合成音テスト、各 OS の UI テスト、ZIP 展開後の起動試験、P10 のサイズ確認を行う。native の RTC テストはローカル UDP で暗号化接続と画面トラックの追加・削除を試す。
- Rustfmt を Rust 1.94.0 の `cargo fmt --all --check` で検証し、差分は CI の失敗とする。通常の push・PR ではバイナリ ZIP を保管しない。非公開リポジトリのデフォルトブランチで手動起動し、テストとサイズ判定が通った場合に限り、試験用 ZIP を Actions の成果物として 5 日間保持する。公開リリースは作成しない。
- Ubuntu で cargo-deny 0.18.9 の advisories / sources、別ジョブで Node 22.17.1 による Worker の `npm ci --ignore-scripts`、`npm test`、`npm audit` を実行。Cargo.lock と package-lock.json は更新しない。Rust の依存ライセンスは対象 OS の cargo metadata から照合し、未知の表記とライセンス文欠落はエラーにする。C/C++ の依存には RustSec / npm の監査が及ばないため、配布前に上流セキュリティ情報と同梱条項を別途点検する。

## 再現

リポジトリのルートで Git、Python 3.10 以降、CMake 3.21 以降、Rustup を使用する。Mac は Xcode、Windows は VS 2022 C++ デスクトップ開発と Windows 11 SDK が必要。初回の取得には GitHub と crates.io への接続が必要。`scripts/deps.py` は既存の出力を上書きしない。再構築には新しい `--prefix` を与え、環境変数も同じ場所に向ける。

[Opus 1.6.1](https://github.com/xiph/opus/tree/22244de5a79bd1d6d623c32e72bf1954b56235be)、[Mbed TLS 3.6.8](https://github.com/Mbed-TLS/mbedtls/tree/82e69999f91126589a28b70dd75b69fbcabe2711)、[libdatachannel 0.25.0](https://github.com/paullouisageneau/libdatachannel/tree/af4d275e6a61ba3da7ed83dec8d2edb63f51a2bc) をタグから取得し、固定コミットと一致した場合だけビルドする。Mbed TLS は DTLS-SRTP を有効にして静的リンク。libdatachannel の gitlink で固定した libjuice、libsrtp、usrsctp、plog を使い、WebSocket・サンプルは除く。Worker との WSS は Rust 側で処理する。RTC のライセンスファイルにはサブモジュールと Rust 依存の告知もまとめる。

### macOS

```bash
rustup toolchain install 1.94.0 --profile minimal --component rustfmt,clippy
export RUSTUP_TOOLCHAIN=1.94.0 MACOSX_DEPLOYMENT_TARGET=14.0
python3 scripts/deps.py
export OPUS_LIB_DIR="$PWD/.local/native/lib" DATACHANNEL_LIB_DIR="$PWD/.local/native/lib"
export OPUS_LICENSE="$PWD/.local/native/licenses/opus.txt" RTC_LICENSE="$PWD/.local/native/licenses/rtc.txt"
export RUSTFLAGS="-C link-arg=-Wl,-rpath,$DATACHANNEL_LIB_DIR"
cargo test --locked --workspace --features native
bash apps/macos/test.sh
PICO_NATIVE=1 bash apps/macos/build.sh
python3 scripts/smoke_package.py dist/PicoVoice-macos-arm64-rtc.zip
python3 benchmarks/evaluate.py P10 dist/PicoVoice-macos-arm64-rtc.zip
```

### Windows 11 x64

x64 Developer PowerShell から実行する。

```powershell
rustup toolchain install 1.94.0 --profile minimal --component rustfmt,clippy
$env:RUSTUP_TOOLCHAIN = '1.94.0'
py -3 scripts/deps.py
$prefix = (Resolve-Path .local/native).Path
$env:OPUS_LIB_DIR = "$prefix/lib"
$env:DATACHANNEL_LIB_DIR = "$prefix/lib"
$env:OPUS_LICENSE = "$prefix/licenses/opus.txt"
$env:RTC_LICENSE = "$prefix/licenses/rtc.txt"
$env:PATH = "$prefix/bin;$env:PATH"
cargo test --locked --workspace --features native
./apps/windows/build.ps1
py -3 scripts/smoke_package.py dist/PicoVoice-windows-x64.zip
py -3 benchmarks/evaluate.py P10 dist/PicoVoice-windows-x64.zip
```

CI からは実 SFU / TURN、Windows 11 実機、マイク・画面の権限、ゲーム音声、音質、長時間性能を判定できない。別途 [実機手順](../benchmarks/README.md) で測定する。試験では ZIP の必須ファイルと整合性を確認し、展開先で起動する。macOS では展開後のアドホック署名も確認し、Windows ではビルド用依存ライブラリを PATH から外す。OS 機能や他端末での起動を保証するものではない。
