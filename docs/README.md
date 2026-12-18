# Pico Voice — MVP 開発仕様一式

仮称 Pico Voice。Windows / macOS 向けの身内専用超軽量 VC アプリ。

## Astra 6.3 等の開発エージェントに渡す方法

ZIP を展開し、展開先を新規リポジトリのルートに置く。エージェントに次の一文を渡す。

> AGENTS.md を最初に読み、docs/ 以下の仕様に従い Phase 0 から MVP の実装・テスト・計測まで自律的に進めてください。未検証の性能を達成済みとしないこと。

- `AGENTS.md` — 開発エージェントへの指示、意思決定ルール
- `docs/01_requirements.md` — 要件定義（正本の一部）
- `docs/02_architecture.md` — クライアント・音声・映像設計
- `docs/03_backend_protocol.md` — サーバーレス基盤・通信契約
- `docs/04_benchmarks.md` — 性能評価・受入基準
- `docs/05_delivery.md` — 実装計画・テスト・成果物
- `docs/06_references.md` — 公式資料、未確定事項
- `Pico_Voice_要件定義書.docx` — 上記 docs を統合した閲覧・レビュー用 Word 文書

Markdown を実装の正本とする。Word 版は同内容の閲覧用。AGENTS.md は作業方法を規定し、要件を緩和できない。

この ZIP は設計資料であり、アプリ・クラウドアカウント・実測結果は含まない。実機・クラウド認証・署名などの操作は環境と権限が必要。
