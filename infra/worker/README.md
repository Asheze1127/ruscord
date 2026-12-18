# Pico Voice の制御サーバー

Cloudflare Worker が HTTPS と WSS を受け、単一の SQLite-backed Durable Object が招待、認証、ルーム、SFU の利用権限と推定通信量を管理する。音声と映像は Realtime SFU に直接送る。SFU を信頼する設計で、参加者間の E2EE は提供しない。

## オフライン検証

```sh
cd infra/worker
npm ci --ignore-scripts
npm test
```

Node.js 22.17.1、TypeScript 5.9.3 で検証。実行時の npm 依存はゼロ。npm キャッシュがあれば `npm ci --offline --ignore-scripts` も利用できる。テストは型検査後に Node 標準テストランナーで Worker のエントリーポイントから DO と管理 CLI までを呼ぶ。ストレージ、時計、WebSocket、Cloudflare 上流はテスト用実装で、外部通信と課金は発生しない。実際の Workers ランタイム、WebRTC の疎通や性能は別途確認する。

## ローカルの実ランタイム確認

Cloudflare アカウント不要。リポジトリのルートで実行する（Linux/macOS、Node.js 22.17.1 以上、OpenSSL、Rust/Cargo、リンク可能な Opus が必要）。

```sh
node infra/worker/scripts/rust-local-e2e.mjs
```

Wrangler 4.173.1 がループバック上の workerd を起動し、Rust デスクトップと同じ HTTP・WebSocket トランスポートで、招待の使用・再利用拒否、2 クライアントの参加・退室、トークン更新、ミュート変更の相互反映を検証する。テスト専用の一時 CA だけを明示的に信頼し、通常の検証ではその CA が拒否されることも確認する。OS の証明書ストアや既存の `.dev.vars` は変更しない。起動時に npm の依存取得が必要な場合があるが、デプロイ、実 SFU/TURN 接続、マイクや画面共有は行わない。

## 運用者の準備とデプロイ

外部公開と費用リスクの承認後にだけ次を行う。既定の `wrangler.toml` は workers.dev とプレビュー URL が無効で外部ルートを持たない。

1. 専用の Cloudflare アカウントまたは対象リソースに限定した管理者で [SFU アプリ](https://developers.cloudflare.com/realtime/sfu/api/) と [TURN キー](https://developers.cloudflare.com/realtime/turn/generate-credentials/) を作成する。アカウント API トークンを Worker に渡さない。
2. 管理者資格情報 `ADMIN_TOKEN` は暗号学的乱数 32 バイトの小文字 hex で作り、秘密管理ツールに保管する。ローカル開発時だけ `.dev.vars.example` を `.dev.vars` にコピーする。秘密は引数、コード、ログ、配布物に含めない。
3. [Wrangler 4.173.1](https://github.com/cloudflare/workers-sdk/releases/tag/wrangler%404.173.1) を検証済みの管理端末に用意する。まずローカルで `wrangler deploy --dry-run --outdir dist/worker` を通す。費用承認後、対象アカウントを `wrangler whoami` で確認する。新規配備で既存の同名 Worker を上書きしない。最初はルートなしで作成し、以下の対話入力で [Workers Secrets](https://developers.cloudflare.com/workers/configuration/secrets/) を登録する。
4. 専用ホストの HTTPS、WebSocket、管理パスの IP 制限と費用アラートを設定する。公開承認後にだけ `wrangler.toml` の先頭、最初のテーブルより前に `routes = [{ pattern = "vc.example.com", custom_domain = true }]` を追加し、実ホスト名に置換して再度 `wrangler deploy` する。設定例のホストは使用できない。HTTP、Origin 付きリクエスト、クエリ文字列を拒否する。

```sh
wrangler deploy
wrangler secret put ADMIN_TOKEN
wrangler secret put SFU_APP_ID
wrangler secret put SFU_APP_SECRET
wrangler secret put TURN_KEY_ID
wrangler secret put TURN_KEY_SECRET
```

## 招待と失効

管理 CLI は環境変数 `PICO_ORIGIN` に検証済みの HTTPS オリジン（末尾 / なし）、`ADMIN_TOKEN` に管理者用秘密を指定する。リダイレクトを拒否する。`issue` だけが招待コードを標準出力に出すため、CI や共有端末では実行しない。

```sh
node admin.mjs issue
node admin.mjs revoke-invite
node admin.mjs revoke-device
node admin.mjs usage
```

- `issue` は 24 時間有効、1 回限りの招待を発行する。対象者に個別の安全な経路で渡し、初回登録に使用する。再発行時は旧コードを `PICO_INVITE` に設定し、先に `revoke-invite` を実行する。
- 登録済み端末を止める場合は端末一覧スナップショットの `device_id` を `PICO_DEVICE` に設定し、`revoke-device` を実行する。セッションと購読を回収し、再認証も拒否する。漏洩時は Worker Secret と上流キーを更新し、発行済み TURN 資格情報の [失効方法](https://developers.cloudflare.com/realtime/turn/generate-credentials/) も確認する。
- `usage` は UTC 月、推定バイト数、警告・拒否状態と未確認のクローズ数を返す。管理 API はいずれも POST で `/v1/admin/invites`、`/v1/admin/invites/revoke`、`/v1/admin/devices/revoke`、`/v1/admin/usage` を使う。

## クライアント契約

[基本仕様](../../docs/docs/03_backend_protocol.md) に沿い、JSON の `request_id` は毎回新しい乱数 ID を生成する。RTC と WS は接続ごとに直近 64 件を重複排除する。アクセストークンは 15 分、更新トークンは 30 日で、更新に成功すると両方が入れ替わる。期限前に更新すると既存 WS を維持する。新しい WS は古い世代を閉じ、再接続後に join が必要となる。更新応答を失って旧トークンしか残らない場合は、対象端末を失効させ、再招待する。

- ルーム ID は `lobby`、`game`、`work`。変更通知に続く snapshot が最新の全状態で、revision に飛びがあれば GET /v1/rooms からも取得できる。ping は 30 秒ごと、最終操作から 90 秒で失効し、30 秒周期のアラームでも掃除する。
- [SFU 接続手順](https://developers.cloudflare.com/realtime/sfu/get-started/connection-patterns/) に従い session を作成する。publish は `{session,kind,mid,sdp,defer:true}` を送り応答の SDP を適用する。接続完了後に各トラックを POST /v1/rtc/ready `{session,track_id}` で提示する。画面を先に、共有音声を後に提示する。subscribe は同室の `track_ids` を 1 件指定し、返された offer に対する answer を renegotiate に渡す。close と unsubscribe ではサーバーが対象 MID を解決して強制停止する。
- POST /v1/rtc/announce `{room_id}` は待機中の画面枠だけを作る。視聴者が POST /v1/rtc/watch `{track_id,watch:true}` で視聴意思を示すと viewers が増える。30 秒以内に共有者が配信して ready を送ると待機枠が実トラックに変わる。視聴者は新しい ID で購読する。watch を false にして意思を撤回でき、共有者が false を送ると待機枠を取り消す。画面の購読を止めると共有音声も止まる。
- HTTP は 64 KiB、WS は 4,096 文字まで。1 分あたり IP 別 HTTP 240 回、エラー 30 回、端末別 WS 120 回、TURN 発行 4 回。参加上限は各ルーム `MAX_MEMBERS`（1〜10）。HTTP 429 時は費用と頻度を確認する。503 CLOSE_PENDING は SFU の停止未確認を意味する。クライアントは直ちにローカル送受信を止める。DO が未確認 MID を永続化して再試行する。[close_track_error](https://developers.cloudflare.com/realtime/sfu/observability/error-codes/) は対象消失を表し、それ以外の不明な失敗は持ち越す。

## 費用管理と実機試験

[Realtime 公式料金](https://developers.cloudflare.com/realtime/sfu/platform/pricing/) は確認時点で SFU / TURN 合算で月 1,000 GB まで無料、超過分 0.05 米ドル/GB。[Durable Objects](https://developers.cloudflare.com/durable-objects/platform/pricing/) と Workers の使用料、アカウント内の他サービスも確認する。

音声 128 kbps、映像 4 Mbps で配信数、購読数と停止未確認分を時間積算する。TURN の資格情報は発行ごとに 3 時間分の 10 人通話を見込み 1.728 GB を別途加算する。実際にリレーを使用しなかった場合も返却しない。既定では 500 GB で警告し、630 GB で映像を止め、700 GB で新規通話も拒否する。運用者は `usage` と公式メーターを照合し、警告時に確認できるよう監視を設定する。ログ保管は既定で無効。推定値は課金の上限を保証しない。発行済み TURN 資格情報の流用や無制限の上流送信をこの Worker だけでは制御できない。

実環境の確認では隔離したテスト用アプリと 2 枚の招待で異なる端末を登録する。別室の購読拒否、同室での双方向音声、長時間ミュートからの解除、UDP 制限時の TURN、視聴開始と解除を確認する。WS 再接続・端末失効後に旧 SFU 購読が閉じ、usage の未確認件数がゼロに戻ることを確認する。最後にテスト端末を失効させる。テスト用 DO の成功を実環境の合格には含めない。
