# 06 公式資料・未確定事項

## 参考資料（2026-12-16 確認）
- str0m（Sans-I/O、機能差分）: https://github.com/algesten/str0m
- CPAL（音声バックエンド）: https://github.com/RustAudio/cpal
- UniFFI（言語バインディング）: https://github.com/mozilla/uniffi-rs
- Cloudflare SFU 概要: https://developers.cloudflare.com/realtime/sfu/
- SFU Connection API: https://developers.cloudflare.com/realtime/sfu/api/
- SFU Sessions / Tracks: https://developers.cloudflare.com/realtime/sfu/concepts/sessions-tracks/
- SFU / TURN 料金: https://developers.cloudflare.com/realtime/sfu/platform/pricing/
- TURN: https://developers.cloudflare.com/realtime/turn/
- Durable Objects 料金・制約: https://developers.cloudflare.com/durable-objects/platform/pricing/
- Windows Graphics Capture: https://learn.microsoft.com/windows/uwp/audio-video-camera/screen-capture
- Apple ScreenCaptureKit: https://developer.apple.com/documentation/screencapturekit
- Apple VideoToolbox: https://developer.apple.com/documentation/videotoolbox

## 未確定・設計上の仮定
| 項目 | 扱い |
|---|---|
| OS 下限 / 人数 | Windows 11 x64 / macOS 14 arm64 / 最大 10 人は暫定。 |
| 性能目標 | Discord の実測値は未取得。90% 削減・絶対値とも未検証。 |
| RTC | str0m と SFU の実相互接続、TURN、H.264 を PoC で確認。 |
| 音声品質 | AEC・ノイズ抑制・Bluetooth / USB の必要性を実機で確認。 |
| 映像 | OS API、GPU、ドライバ、対象ゲームの対応差を検証。 |
| 運用費 | 無料枠は共有・変更可能。推定上限は課金保証ではない。 |
| 配布 | 署名・Apple Developer 登録・クラウド認証はユーザーの環境に依存。 |

本仕様は設計・開発指示であり、ビルド済みアプリや測定済みの性能値を提供するものではない。技術選定は第一候補であって、実測で裏付けるまでは確定しない。
