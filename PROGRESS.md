# Pico Voice 開発記録
2026-12-16 JST。docs/ 以下全9資料を確認。Markdown が正本。新規実装。現在 Phase 0〜1。
この作業環境ではルートの .git が作成不可。Git 操作は
`export GIT_DIR="$PWD/.local/history" GIT_WORK_TREE="$PWD"` をルートで設定し main を利用。

Phase 1　Rust 1.94.0、libopus 1.6.1 で音声ライブラリと合成ループバックをビルド。cargo test -p pico-audio --locked は11件合格。計測器15件合格、benchmarks/codec.sh mac-arm64 で短時間計測。Phase 2〜4 を並行実装中。

Phase 2〜4　Rust 制御・FFI・RTC・Worker・AppKit 連携・Win32 クライアントを実装しコミット済み。Mac ローカル試験版（RTC 非同梱）の --self-test と .app 内 --smoke-test が成功（以前の _RegisterApplication SIGABRT は再現せず）。

2026-12-16 検証　cargo test 53 件、Worker 21 件（行 97.84%）、benchmarks 15 件、scripts 4 件が合格。Rust の行カバレッジは 88.81%（net.rs を 38.6% → 78.7%）。結果の一覧と未実行の理由は IMPLEMENTATION_STATUS.md。実 SFU・Windows 実機・Discord 比較・libdatachannel を用いた native ビルドは未実施（BLOCKERS.md）。

2026-12-17 ローカル検証　実行環境の制限が緩み（ループバック bind、GitHub、crates.io、npm に到達）、以前 BLOCKED としていた項目を実行した。libdatachannel v0.25.0 を正規ソースから構築し、`--features native` の全テスト（実 ICE・DTLS-SRTP・RTP の 2 ピア）が合格。RTC 同梱の Mac アプリがビルドでき --smoke-test 成功、ZIP は 2.12 MiB。Worker は workerd（`wrangler dev --local`）で招待・認証・WebSocket の 23 項目が合格（`infra/worker/scripts/local-e2e.mjs`）。clippy は警告なし。実 SFU・Windows・Discord 比較は引き続き未実施（BLOCKERS.md）。
