# Claude への引き継ぎ — Pico Voice
以下をそのまま次のセッションへの指示としてください。

このリポジトリの開発を中断地点から自律的に続けてください。まず AGENTS.md、docs/AGENTS.md、docs/README.md と docs/docs/01〜06、PROGRESS.md、TASKS.md、DECISIONS.md、BENCHMARKS.md、BLOCKERS.md、IMPLEMENTATION_STATUS.md を読む。Word は正本の統合閲覧版。ユーザーは Windows 11 x64 と macOS 14+ arm64、Rust 中心で Discord より軽い招待制 VC を希望。WebView・Electron・Tauri・常時自前サーバーは不可。承認待ちで止まらず、課金・外部公開・機密送信・破壊的操作はしない。実測のない PASS、ダミー成功、性能ゲート緩和は禁止。未コミットの実装を捨てない。

## 作業環境
プロジェクトルートで実行。通常の .git が作れない環境のため、.git が未作成で .local/history が存在するときのみ次を実行。
```sh
export GIT_DIR="$PWD/.local/history" GIT_WORK_TREE="$PWD"
git status -sb
git log -5 --oneline
export OPUS_LIB_DIR=/opt/homebrew/Caskroom/miniconda/base/pkgs/libopus-1.6.1-h1a92334_0/lib
export DYLD_LIBRARY_PATH="$OPUS_LIB_DIR"
cargo test --workspace --offline
cargo check --workspace --all-targets --all-features --offline
(cd infra/worker && npm test)
python3 -m unittest discover -s benchmarks
bash apps/macos/test.sh
```
通信制限のある環境。Rust stable は1.94.0。実 SFU、別 NAT、Windows 実機、Discord 同一条件比較は未検証。ローカルの libopus はハッシュ照合済み。別アプリ同梱の libdatachannel はバージョンと署名検証の制約で流用禁止。正規の v0.25.0 ソースから構築、DATACHANNEL_LIB_DIR を設定して --features native。UDP bind 不可なら CI に回す。手動作業待ちは書き残し、他の作業を進める。

## いまの状態
初回記録 2026-12-16 JST。並行担当の一部が上限停止。音声・ベンチをコミット済み。Rust 内の model/net/session/media とテスト、Worker、RTC、両 OS 実装がディスクに存在する。未コミットも含む。include/pico.h と include/protocol.md を境界とする。音声コールバックはロックしない。共有は announce → watch intent → publish → subscribe → renegotiate。backend の src と core/net.rs の契約を照合。まず core の controller と C ABI を統合し、Mac 設定・配布、Windows build、CI、ドキュメント・試験と測定を完了する。以降は下の更新記録と TASKS.md を優先。

### 19:50 JST 更新
controller と FFI は接続済み。Mac の設定・ビルド完成。下記で再現。
```sh
bash apps/macos/build.sh
"dist/Pico Voice.app/Contents/MacOS/Pico Voice" --self-test
scripts/coverage-mac.sh
```
録音・外部送信なしで合成テスト可能。GUI の通常起動は未検証。残りは実 SFU 接続確認、エラー処理、カバレッジ、配布など。以降も進捗ファイル・最新 Git を優先する。
