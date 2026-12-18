> 最新の追試・変更・未検証項目は [README.md](README.md) に記載。以下は前回時点の記録です。

# 実行環境の制約
最終確認 2026-12-17 JST。ネットワークとサンドボックスの制限は実行環境ごとに変わる。**BLOCKED と書く前に、その場で再確認する**（下の取得・bind は 12-16 に失敗し、12-17 に成功した）。

## 解消済み（12-17 の環境で確認）
- TCP / UDP のループバック bind は成功。ローカル UDP を使う RTC テストと `wrangler dev` が実行できる。
- github.com、static.rust-lang.org、index.crates.io、registry.npmjs.org に到達できる。libdatachannel v0.25.0 を `scripts/deps.py` で正規ソースからビルドできた（固定コミット照合済み）。cmake は PyPI の公式 wheel を一時 venv に入れて使用。
- rustfmt・clippy は rustup で導入した。clippy は警告なし。rustfmt は書式差分あり（TASKS.md）。

## 現在の制約
- macOS 26.0 arm64 のみ。Windows 実機、通話相手、同一ゲームシーン、別 NAT、測定治具なし。
- Cloudflare 認証・SFU アプリ・TURN キーなし。実 SFU との接続、TURN、複数人の実通話は未実施。デプロイ・外部公開・課金・配布署名は承認なしに実行しない。
- Worker の上流 URL は `rtc.live.cloudflare.com` 固定。実 SFU なしでは RTC 系 API は 503 で止まる（ローカル確認ではここまでを検証）。
- Rust クライアントは https かつ OS の証明書検証を要求する。`wrangler dev --local-protocol https` の自己署名証明書には接続できないため、実クライアントとローカル Worker の結合は未実施。
- Discord との同一条件比較、ゲーム併用、長時間試験は環境がなく未実施。
- `.git` パスは読み取り専用。代替 Git メタデータの場所は PROGRESS.md。
