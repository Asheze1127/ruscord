# 残作業（優先順）
1. 実 SFU（Cloudflare Realtime）での接続・複数人・TURN 検証。無料プランの Cloudflare アカウントでの SFU アプリ・TURN キー作成と、デプロイの承認が必要
2. Windows 実機: `scripts/deps.py` と `apps/windows/build.ps1` のビルド、WASAPI・Graphics Capture、Win32 UI、RTC 同梱 ZIP の P10。CI の windows-2025 で先に確認
3. Mac / Windows の GUI 通常起動、メニューバー / トレイ、デバイス切替、権限拒否の実機確認
4. 実クライアントとローカル Worker の結合（TLS 信頼の扱いを決める。OS の証明書ストアは変更しない）
5. 実機計測 B01〜B06（Discord 同条件比較、ゲーム併用、長時間）と P01〜P10 の判定
6. 完了: Rust 1.94.0 で `cargo fmt --all --check` 合格。
7. 全項目合格まで公開しない。進捗は IMPLEMENTATION_STATUS.md
