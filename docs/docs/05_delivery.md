# 05 実装計画・テスト・成果物

## リポジトリ構成（初期案）
`crates/core`（状態・公開 API）、`crates/audio`（I/O・Opus・ミキサー）、`crates/rtc`（SFU / ICE / transport）、`crates/video`（映像の抽象化）、`crates/platform-windows` / `platform-macos`、`crates/bindings`、`apps/windows`、`apps/macos`、`infra/worker`、`benchmarks`、`docs/adr`、`.github/workflows`。必要がなければ crate を細分化しすぎない。Core には OS UI 型を持ち込まない。将来モバイル版用に音声デバイス・通信・通知を trait 等で分離。

Core API の最小契約: connect(room_id), disconnect(), set_muted(bool), set_deafened(bool), set_user_volume(member_id, gain), set_audio_devices(input, output), start_share(source, quality, audio), stop_share(), subscribe_share(track), unsubscribe_share(track), snapshot(), events(), stats()。操作は非同期結果を返し、失敗は型付きエラーで通知。状態遷移は Disconnected → Connecting → Connected → Reconnecting / Disconnecting → Disconnected。映像状態は Idle → Starting → Sharing / Watching → Stopping → Idle。VC と映像の失敗を分離。

## Phase / ゲート
| Phase | 実装内容 | 完了条件 |
|---|---|---|
| 0 | Discord 基準測定、依存 API 調査、構成 ADR | 計測手順と結果 / BLOCKED 理由。 |
| 1 | CLI 音声 PoC、ローカルループバック、Opus、ミキサー、メモリ計測 | 単体試験と実機音声。 |
| 2 | Worker / DO、招待、SFU、TURN、複数人 CLI | Mac ↔ Win 2 / 5 人 VC、P02 / P04 仮評価。 |
| 3 | ネイティブ GUI、トレイ、デバイス操作 | F01〜F05 / F09 / F10 合格、性能再測定。 |
| 4 | 画面共有 / 視聴 / 共有音声 | F06〜F08 合格、VC 単体の性能退行なし。 |
| 5 | 実機 E2E、ゲーム併用、長時間、配布 | F01〜F10 と P01〜P10 合格。 |

Phase 2 の性能仮評価で不合格なら先にプロファイル・修正し、GUI を追加する前に再評価。GUI / 映像追加後の再測定を必須とする。未承認の本番展開や課金は行わず、ローカル・モック・テスト環境で可能な範囲を実行。

## テスト・CI
単体: PCM 変換、ring buffer、Opus roundtrip、ジッタ・損失、gain / mute、状態遷移、イベント重複、認証失効、コスト上限。統合: 2 端末 CLI、ルーム分離、SFU API の実モードと mock、TURN、認証・再接続、購読停止。セキュリティ: 他人の session / track 操作、招待再利用、期限切れトークン、過大入力、ログ漏えいを拒否。実機 E2E: 権限拒否、デバイス切替、スリープ復帰、画面共有選択・停止、共有音声と VC の分離、トレイ格納、終了時資源解放。

CI は macOS arm64 と Windows x64 のネイティブ runner で fmt / clippy / test / release build を実行。Mac からの cargo-xwin は任意の補助手段で、Windows 実機の代替ではない。依存・Rust バージョン・lockfile 固定、ライセンス監査・脆弱性確認、unsafe FFI の安全条件を明記。CI secrets をログへ出さない。

## 提出物・配布
Windows は x64 exe / 必要 DLL を含む ZIP、Mac は arm64 .app の ZIP。マイク・画面権限説明、Mac Info.plist、署名・notarization / SmartScreen の注意を記載。外部配布署名は鍵・アカウントが必要で、未署名の試験版と正式配布を区別。手動で OS の安全機構を無効化する運用は要求しない。

必須提出物: ソース、README（起動・ビルド・設定・招待・障害対応）、環境変数サンプル（秘密値なし）、デプロイ手順、CI、テスト、ADR、性能報告、`IMPLEMENTATION_STATUS.md`。要件 ID ごとに証拠を追跡し、未実行・不合格・既知制約を明記する。
