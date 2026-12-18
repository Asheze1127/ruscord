> 最新の追試・変更・未検証項目は [README.md](README.md) に記載。以下は前回時点の記録です。

# 受入状況

最終更新 2026-12-17 JST（macOS 26.0 arm64、Rust 1.94.0、libopus 1.6.1）。
**どの要件もリリース合格ではない。** F01〜F10 は「実 SFU・実端末・Windows 実機」が必要な受入条件を満たしておらず、下表の「実行済みの証拠」は部品単位の試験に限る。部品試験の通過を PASS とは記録しない。

状態: PASS / FAIL / BLOCKED / NOT_RUN（docs/AGENTS.md の定義）。

## 実行した検証（この環境で再現済み）

| コマンド | 結果 |
|---|---|
| `cargo test --workspace --offline` | 53 件合格（11 スイート） |
| `cargo check --workspace --all-targets --all-features --offline` | 成功 |
| `(cd infra/worker && npm test)` | 21 件合格。行 97.84% / 分岐 94.99% |
| `python3 -m unittest discover -s benchmarks` / `-s scripts -p '*_test.py'` | 15 件 / 4 件合格 |
| `bash apps/macos/test.sh` | 合格（ビットストリーム・入力検証） |
| `bash apps/macos/build.sh` → `--self-test` | 実 Opus 経路の往復成功。音声試験中に映像モジュール未ロード。映像ブリッジは必要時にロード可 |
| `"dist/Pico Voice.app/Contents/MacOS/Pico Voice" --smoke-test` | 成功（AppKit + Rust + 映像ブリッジ）。以前の `_RegisterApplication` SIGABRT は再現しない |
| `cargo test --locked --workspace --features native`（libdatachannel v0.25.0 を `scripts/deps.py` で構築） | 53 件合格。`encrypted_loopback_and_late_share`: 実 libdatachannel の 2 ピアがループバック UDP で ICE・DTLS-SRTP・RTP を確立し、後から画面トラックを追加できる（SFU には接続しない） |
| `wrangler dev --local --local-protocol https`（workerd）+ `infra/worker/scripts/local-e2e.mjs` | 23 項目合格: 招待の単回消費、再利用拒否、表示名検証、WebSocket 参加・移動・ミュート反映・pong、不明イベント拒否、refresh ローテーションと旧トークン拒否、クエリ・Origin 拒否、SFU 資格情報なしで RTC が 503。実 SFU は含まない |
| `cargo clippy --locked --workspace --all-targets --features native` | 警告なし。`cargo fmt --all --check` は約 180 か所の書式差分（意味は変わらない。リリース前に適用） |
| `PICO_NATIVE=1 bash apps/macos/build.sh` → `--smoke-test` | 成功（RTC 同梱の Mac アプリ。未署名の試験版） |
| `scripts/coverage-mac.sh`（Rust） | 行 88.81%（core/net.rs 78.7%、core/session.rs 81.9%、core/control.rs 90.8%）。ネットワーク I/O の `connect` / `Feed` は未カバー |

## 要件

| ID | 状態 | 実行済みの証拠（部品単位） | 残課題 |
|---|---|---|---|
| F01 招待・表示名 | NOT_RUN | Worker: 招待の原子的消費・失効・取り消し、refresh ローテーション、失効端末の拒否（テストとローカル workerd での単回消費・再利用拒否・旧 refresh 拒否） | 実端末の登録、再起動後の認証維持、Keychain / Credential Manager 保存 |
| F02 VC ルーム | NOT_RUN | Worker: 定員・移動・二重参加・epoch fencing（テストとローカル workerd の WebSocket 実通信）。core: snapshot 検証 | 3 ルームのメンバー同期（実クライアント間） |
| F03 複数人通話 | BLOCKED | Worker: ルーム・セッション分離（テストとローカル workerd）。audio: 合成 Opus ループバック（1 送信 + 4 受信）。rtc: 実 libdatachannel の 2 ピア暗号化接続 | 実 SFU、Mac ↔ Windows 相互接続（Cloudflare 認証・Windows 実機なし） |
| F04 音声操作 | NOT_RUN | audio: gain / mute / limiter。core: 復旧時に手動ミュートを保持 | デバイス選択・発話表示・Deafen の実機確認 |
| F05 常駐 | NOT_RUN | `--smoke-test` 成功 | メニューバー / トレイ格納、明示終了時の資源解放（GUI 通常起動は未検証） |
| F06 画面共有 | NOT_RUN | core: 共有失敗で VC を落とさない、公開失敗でルート未設置。rtc: 接続後の画面トラック追加（実 libdatachannel） | ScreenCaptureKit / Windows Graphics Capture での実キャプチャと権限 |
| F07 画面視聴 | NOT_RUN | core / media: 視聴ゼロで映像解放、明示購読のみ、有界キュー。Worker: 待機中は SFU 資源ゼロ | 実映像の受信・復号・拡大表示 |
| F08 共有音声 | NOT_RUN | core: 共有音声は独立 mid・独立状態。Worker: 画面音声を別トラック化 | 実ゲーム音声の取得と VC 再取り込み防止 |
| F09 接続復旧 | NOT_RUN | Worker: 心拍期限・Hibernation 復帰。core: 退出とミュートを復旧で誤解除しない | 実通信断、デバイス抜去、スリープ復帰 |
| F10 計測 | NOT_RUN | media: 統計は 1 Hz で公開、RTCP RTT（DLSR・ラップ対応） | UI 表示とローカル保存の実機確認 |

## 性能ゲート

| ID | 状態 | 証拠 | 残課題 |
|---|---|---|---|
| P01 待機メモリ | NOT_RUN | — | 認証済み・ルーム外での測定（B01） |
| P02 5 人 VC メモリ | BLOCKED | 合成 Opus のみ（BENCHMARKS.md、ゲート判定には使えない） | 実 VC と Discord 同条件比較 |
| P03 10 人 VC メモリ | NOT_RUN | 同上 | 実 VC |
| P04 5 人 VC CPU | NOT_RUN | 同上 | 実 VC |
| P05 ゲーム性能 | BLOCKED | — | ゲーム・Discord・FPS 計測環境なし |
| P06 音声遅延 | NOT_RUN | — | 同一時計の測定治具と相手端末 |
| P07 起動 | NOT_RUN | — | 初回 UI 操作までを 10 回計測 |
| P08 映像性能 | NOT_RUN | — | 実 SFU と 1080p30 受信 |
| P09 停止時資源 | NOT_RUN | core / Worker の単体試験は上記 F07 | 実映像での 60 秒以内解放の計測 |
| P10 配布容量 | NOT_RUN | Mac RTC 同梱 ZIP（未署名の試験版）は 2.12 MiB で `evaluate.py P10` が数値判定 PASS（Mac ローカル版は 0.88 MiB）。ZIP 展開後の起動は未確認（`dist/` のアプリでは `--smoke-test` 成功） | Mac は署名・展開後の起動を確認して判定する。Windows ZIP は Windows 実機または CI で測定 |

## 既知の制約

[BLOCKERS.md](BLOCKERS.md) を参照。クラウドへのデプロイ・外部公開・課金・署名は未実施。
