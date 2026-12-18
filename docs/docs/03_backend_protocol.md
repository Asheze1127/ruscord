# 03 サーバーレス基盤・通信契約

## インフラ
Cloudflare Workers（HTTPS API、認証、SFU API プロキシ）+ SQLite-backed Durable Objects（コミュニティ状態、WebSocket Hibernation）+ Cloudflare Realtime SFU / TURN。自前 VPS・常時稼働コンテナ・音声記録 DB は不要。単一コミュニティを初期構成とし、環境変数で最大参加者を制限する。サーバー制御コードは TypeScript を許容（クライアントに JS ランタイムを持たせない）。

## データモデル
- Member: member_id, display_name, created_at, revoked_at。表示名は最大 32 文字。
- Device: device_id, member_id, refresh_hash, expires_at, revoked_at。端末ごとに失効可能。
- Invite: invite_hash, expires_at, remaining_uses。暗号学的乱数 128 bit 以上、既定 1 回・24 時間。管理者 CLI で発行・失効。
- Room: room_id, name, max_members=10, revision。Presence: member_id, device_id, room_id, connection_epoch, mute, deafen, last_seen。
- Track: owner_device_id, room_id, kind（mic / screen / screen_audio）, SFU session_id, track_name, generation。映像・音声そのものは保存しない。

## API 契約（v1）
| Method / Path | 入出力・制約 |
|---|---|
| POST /v1/invites/redeem | invite, display_name → access / refresh token, member_id, device_id。招待を原子的に消費。 |
| POST /v1/auth/refresh | refresh → 新 access / refresh（ローテーション）。 |
| GET /v1/rooms | 認証済みルームとメンバーのスナップショット。 |
| GET /v1/ws | TLS WebSocket。Bearer をヘッダで渡す。再接続時 snapshot。 |
| POST /v1/rtc/session | room_id, request_id → SFU session。本人かつ参加済みのみ。 |
| POST /v1/rtc/publish | session, kind, SDP 等 → SFU 応答。共有者の排他制御。 |
| POST /v1/rtc/subscribe | session, track ids, SDP 等 → SFU 応答。同室かつ許可トラックのみ。 |
| POST /v1/rtc/renegotiate | session, SDP → SFU 応答。必要時のみ。 |
| POST /v1/rtc/unsubscribe | session, track ids → 停止結果。 |
| POST /v1/rtc/close | session → トラック・セッション解放（再実行可能）。 |
| POST /v1/rtc/turn | 本人の短命 TURN 資格情報（必要時）。 |

パスと JSON は本アプリの契約。Cloudflare upstream の endpoint / SDP 手順は公式 Connection API に合わせる。生の任意 URL をプロキシしない。サーバーが session / track 所有権を検証。HTTP エラーは error.code, message, request_id。400 / 401 / 403 / 409 / 429 / 503 を使い分ける。

## 状態同期・安全性
WebSocket envelope: {v:1,type,request_id,room_id,revision,payload}。client: join, leave, mute_changed, deafen_changed, ping。server: snapshot, member_joined, member_left, member_updated, track_added, track_removed, error, pong。イベントの revision 欠落時は snapshot 再取得。同じ request_id は重複処理しない。heartbeat 30 秒、期限 90 秒を初期値。再接続は指数バックオフ + jitter、1〜30 秒。旧 epoch を失効し同一端末の二重音声を防ぐ。退出後に既存 SFU 購読も閉じる。

TLS と DTLS-SRTP 必須。SFU は信頼境界内であり、利用者間 E2EE を保証しない。認証トークンは短命（access 15 分、refresh 30 日を初期値）。秘密鍵・招待・トークン・SDP を通常ログに出さない。Workers secret に SFU / TURN 秘密鍵を置き、クライアントに配布禁止。管理操作はサーバー管理者のみ。レート制限とエラー監査を実装。

## コスト制御
公式料金確認時点で SFU / TURN の共有無料枠は月 1,000 GB egress、超過 $0.05/GB。音声 32 kbps・10 人全員常時送信・各 9 人受信なら 1 時間約 1.30 GB（ヘッダ除外）。映像 3 Mbps・9 視聴者は約 12.15 GB/h。デフォルト月 700 GB のアプリ推定上限、500 GB で警告。超過リスク時は新規映像を停止し既存映像を終了、最終的に新規 VC も拒否して運用者に通知。利用量はサーバー側で共有者・購読数・最大ビットレート・時間から保守的に計算し永続化、実メーターと照合。クライアント報告のみを信頼しない。推定上限は請求上のハードキャップではない。クラウド課金設定・他アプリ利用・誤差を確認し、課金リスクを承認するまで外部公開しない。
