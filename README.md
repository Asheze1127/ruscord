# Ruscord / Pico Voice
Windows 11 x64・macOS Apple Silicon 向けの、招待制ボイスチャット＋画面共有アプリです。これは **ビルド用ソース ZIP** です。Windows 用 EXE や Mac 用 .app、運用中のサーバー、秘密鍵は含んでいません。

## ビルドして試す
[OS 別の手順](docs/ci.md) の macOS または Windows 11 x64 の節に従ってください。RTC を含む構成を選び、ビルド後に `scripts/smoke_package.py` を同じ OS で実行すると、配布 ZIP を新しいフォルダに展開してオフライン起動を検証できます。Windows の操作は [Windows ガイド](apps/windows/README.md)、招待・サーバー設定は [Worker ガイド](infra/worker/README.md) を参照。実通話は、自分で用意した認証済み Worker/SFU が必要です。

## 今回の変更
- Windows の画面共有: AVC 形式のヘッダーと 1・2・4 バイト長の H.264 サンプルを扱えるようにしました。長さの先頭が開始コードに似ているときも、エンコーダーが宣言した形式を優先します。境界値を含む回帰テスト付き。
- Worker: 同じ部屋一覧の変更を各接続に送る際、差分計算・JSON の作成は一度だけ。無変更の heartbeat が他人へ配信されないことも検証しています。
- 両 OS の CI: 作成した ZIP を別フォルダに展開し、CPU アーキテクチャ、同梱ファイル、起動を検証するよう変更。公開リリースは行いません。
- Rust の書式を整え、CI で書式検査を必須化。開発用 CA を OS に登録せずに Rust クライアントとローカル Worker を検証する試験入口を追加しました（本番の証明書検証は緩和していません）。

## 今回実行した範囲（2026-12-19 JST、Linux x64）
| 対象 | 結果 |
|---|---|
| Rust 1.94.0: cargo test --locked --workspace | 53 件合格。別起動を必要とするローカル HTTPS Worker 試験は通常スイートで除外 |
| Rustfmt | cargo fmt --all --check 成功 |
| Worker | TS コンパイル、Node テスト 22/22、行カバレッジ 97.87% |
| Windows 向け共通 C++ ポリシー | GCC C++20・警告をエラー扱いで合格。ASan/UBSan 合格（LSan は環境制約で無効）。Win32 アプリ自体の起動検証ではありません |
| 計測・パッケージツールの Python テスト | 22 件合格・OS 固有 2 件スキップ |
| 合成 Opus 音声試験 | 10 人相当・5% 損失、音声出力と損失補間を確認。実通話・性能の合否判定には使っていません |

## 未確認
実機上のマイク・画面共有、両 OS での最新 ZIP 起動、ローカル Wrangler と Rust の HTTPS/WSS 結合完走、実 Cloudflare SFU/TURN を介した通話、Discord との同一条件の負荷比較は今回未確認。ローカル Wrangler 試験は実行環境制限で完走を確認できませんでした。今回の改修で「Discord より軽い」「配布可能」とは判定していません。受入条件は [性能基準](docs/docs/04_benchmarks.md)。以前の計測や引継ぎ記録と、上表の今回結果は別です。
# ruscord
