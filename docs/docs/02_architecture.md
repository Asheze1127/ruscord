# 02 クライアント・メディア設計

## 採用方針
| 層 | 第一候補 / 制約 |
|---|---|
| Core / UI | Rust stable / Windows: windows-rs + Win32、Mac: AppKit + Swift（SwiftUI は計測で同等なら許容）。WebView 禁止。 |
| FFI | UniFFI の Swift バインディング（または薄い C ABI）。音声フレームを UI FFI に流さない。 |
| Audio | CPAL（WASAPI / CoreAudio）、libopus バインディング、固定容量 ring buffer、リサンプラ。 |
| RTC | str0m（Sans-I/O） + UDP / TLS HTTPS / WSS。SFU は Cloudflare Realtime を第一候補。 |
| Screen | Win: Windows.Graphics.Capture + D3D11 / Media Foundation、Mac: ScreenCaptureKit + VideoToolbox / Metal。 |
| Config | TOML または JSON。秘密情報は Windows Credential Manager / macOS Keychain。 |

UI → Core API → Room/Session Manager → Audio Engine + Video Engine（必要時のみ）→ RTC Transport → SFU。制御は HTTPS / WSS、メディアは WebRTC（ICE / DTLS-SRTP）。UI と通信・音声は分離。映像は別モジュール、終了時に GPU サーフェスを解放。別プロセス化は計測で必要なら採用し、全プロセス合計を評価する。

## 音声エンジン
- 48 kHz、モノラル、Opus 20 ms フレーム、32 kbps を初期値（24〜48 kbps を調整可能）。入力デバイスのレートを交渉し必要時のみ変換。VBR / DTX / in-band FEC を対応状況に応じて使用。
- 音声 callback は待ち・ロック・ヒープ確保・ログ・ネットワーク I/O を避ける。事前確保バッファへ転送。ネットワーク処理は別ワーカー。バッファは有界、溢れ時は計測し古い音声を破棄。
- 各リモート音声を復号し時刻順に jitter buffer へ（初期 40〜60 ms、上限 120 ms の暫定値）。PLC / FEC、クロックずれ、欠損・並べ替え対応。受信者ごとの gain、クリッピング防止、ミックス後に出力。
- マイクミュートは送信前に適用し未送信バッファを破棄。Deafen は出力停止とマイクミュートをセットにする。復帰時の従前の手動ミュートを保持。ヘッドセット利用を基本とし、AEC / ノイズ抑制は必要な場合に追加・計測。スピーカー利用時のエコー検証は必須。

## 画面共有エンジン
- OS の選択画面・権限に従い取得。H.264 のハードウェアエンコード / デコードを優先、720p30: 1.5 Mbps / 1080p30: 3 Mbps を初期設定。制限・解像度変化・PLI・IDR 要求へ対応。回線悪化時は解像度、FPS、ビットレートを下げ、VC 優先。
- GPU サーフェスからエンコーダーへ極力直接渡し、NV12 等に変換。OS API とドライバが対応する場合のみ Zero Copy。最大 3 フレームの有界キューを目安に古いフレームを落とす。ハードウェア非対応時は 720p 等に制限、CPU 代替は明示許可時のみ。
- Win のゲーム音声は対象プロセス loopback を優先し、全システム loopback は明示選択かつ VC 再取り込みを防げる場合のみ。Mac は ScreenCaptureKit で自アプリ音声除外を試す。保護コンテンツ・排他フルスクリーン等は保証外。共有音声とマイクは別 Opus トラック（共有音声は必要に応じステレオ）。
- 非共有時はキャプチャ・エンコードなし。非視聴時はデコード・描画・映像購読なし。視聴者ゼロ時は映像送信を停止し、再購読時にキーフレームから復帰。映像停止で VC を切断しない。

## 技術選定ゲート
str0m はネットワーク I/O、TURN クライアント連携、メディアコーデック、適応ジッタ処理等を利用側が補う必要がある。公式資料に沿って接続・コーデック・NAT 越えを先に実証。失敗または性能・品質基準未達なら、native libwebrtc / LiveKit Rust SDK + 対応マネージド SFU を比較し ADR で決定。LiveKit SDK は Cloudflare SFU のドロップイン代替ではない。WebView への変更、性能基準緩和、常時自前サーバー追加は禁止。
