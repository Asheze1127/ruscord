# ADR 001　ネイティブ境界と RTC の検証方針
2026-12-16 採用（RTC は検証候補）。Rust 1.94、薄い C ABI、AppKit と Win32。Swift・C++ の制御面は JSON、音声はデバイス層から固定長キューに渡す。映像は選択後に限りハードウェア経路を構築する。UI 実装間で共通の状態機械とメディア処理を使い、クライアント側の JS と async ランタイムを避ける。

[CPAL](https://github.com/RustAudio/cpal) がオフラインキャッシュになく、各 OS 標準 API を直接使いデバイス固有の制御も同じ層に集約する。Opus は両 OS で同じ libopus 1.6.1 を使う。音声の callback と UI を切り離す。

[str0m](https://github.com/algesten/str0m) は取得不能で動作実証できず、TURN・ソケット統合が別途必要。[libwebrtc](https://webrtc.googlesource.com/src/) はメディア処理の重複とビルド規模、[LiveKit](https://github.com/livekit/rust-sdks) は SFU 変更が必要になる点を考慮。既存の [Cloudflare 接続契約](https://developers.cloudflare.com/realtime/sfu/api/) を維持して [libdatachannel](https://github.com/paullouisageneau/libdatachannel) の C API で ICE・DTLS-SRTP を使う構成を検証する。独自暗号や平文代替は設けない。ネイティブライブラリ未導入でも単体検証ができるよう機能を分ける。実測の優位は未確定で、接続・配布容量・P02/P04 不合格なら他候補を再評価する。
