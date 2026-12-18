# pico-rtc

本番向けの `native` 構成は [libdatachannel v0.25.0](https://github.com/paullouisageneau/libdatachannel/tree/af4d275e6a61ba3da7ed83dec8d2edb63f51a2bc) の 64 bit C ABI を使います。バージョン差で構造体配置が変わるため、配布時は同じビルドのライブラリを同梱してください。機能を外したローカル構成では `Peer::new` が `Unavailable` を返し、ネットワーク接続は開始しません。

## テスト

リポジトリ直下で `cargo test --locked -p pico-rtc` を実行すると、SDP、RTP、RTCP、受信キュー、IDR 待機、無効構成を確認できます。ネイティブのテストは次の順で実行します。

1. Xcode または Visual Studio と CMake がある対象機で `python3 scripts/deps.py` を実行します。既に作成済みの場合は再利用します。
2. macOS では `export DATACHANNEL_LIB_DIR="$PWD/.local/native/lib"` を設定します。Windows PowerShell では `$env:DATACHANNEL_LIB_DIR = (Resolve-Path .local/native/lib).Path` と `$env:PATH = "$(Resolve-Path .local/native/bin);$env:PATH"` を設定します。
3. `cargo test --locked -p pico-rtc --features native` を実行します。`tests/local.rs` は同一ホストの 2 Peer 間で ICE、DTLS-SRTP、Opus、映像の追加・中止・再開、断片化した Annex B の再構成、映像停止後の音声を確認します。UDP が必要です。実デコード、SFU、NAT 越え、TURN は対象外です。

## 運用上の注意

[接続手順](https://developers.cloudflare.com/realtime/sfu/get-started/connection-patterns/) に沿って、公開ごとに offer と accept、購読ごとに answer とサーバーへの再交渉を直列化します。通信結果が不明の場合はセッションを再作成します。MID は同一 Peer 内で再利用しません。共有停止後は古い ID のコールバックを無視します。受信側は IDR 到着まで予測フレームを破棄し、最大毎秒 2 回キーフレームを要求します。

[libdatachannel の ICE 仕様](https://github.com/paullouisageneau/libdatachannel/blob/v0.25.0/DOC.md) に合わせ、TURN のユーザー名・資格情報は URL エンコードします。同梱予定の libjuice は UDP に限定され、TCP/TLS 経由の TURN が必須な回線は未対応です。B06 は別 NAT 間で直接 UDP を制限し、許可した TURN UDP 宛てのみで会話を確認します。UDP 全遮断も別に記録してください。SDP と資格情報はログに残しません。

通信量は符号化後の本体バイト数です。実際の課金量や OS の転送量とは異なります。RTT は [RFC 3550](https://www.rfc-editor.org/rfc/rfc3550.html#section-6.4.1) の受信報告から算出し、報告がない間は欠測です。ジッタは受信音声中の最大値、損失は現在購読中の音声を合算した累積値です。
