# Pico Voice Web（スマホ音声通話 MVP）

iPhone Safari / Android Chrome から、Mac / Windows と同じ通話部屋に入るための依存なしのWebクライアント。招待コードで端末登録し、雑談・ゲーム・作業に参加、音声の送受信、ミュート、退室に対応。モバイルの画面共有・バックグラウンド通話の保証は対象外。

## 既存のリポジトリに入れる

ZIPの `apps/web/` を既存リポジトリの `apps/web/` に置く。リポジトリ直下で同梱パッチを適用する（ローカルのWindows CI修正には触れない）。

```bash
git apply --check /path/to/pico-voice-worker-web.patch
git apply /path/to/pico-voice-worker-web.patch
```

## Vercelへ置く

Vercelで既存のGitリポジトリを選ぶ。**Root Directory = `apps/web`**。Framework Preset = Other、Build Command = `npm run build`、Output Directory = `dist`（後ろ3つは同梱 `vercel.json` でも指定）。Project → Settings → Environment Variables で追加：

| 環境 | Key | Value |
| --- | --- | --- |
| Vercel Production | `PICO_WORKER_ORIGIN` | `https://pico-voice.m-k-h11272005.workers.dev` |
| Cloudflare Workerの公開変数（下記） | `WEB_ORIGIN` | Vercelで実際に割り当てられた Production URL、例：`https://pico-voice-web.vercel.app` |

どちらも末尾の `/` とパスは付けない。Vercelの変数はビルド時に公開設定として埋め込まれる。URL変更時はVercelを再ビルド。Vercelにはこれ以外の環境変数は不要。**`ADMIN_TOKEN`、`SFU_APP_SECRET`、`TURN_KEY_SECRET` など既存の秘密情報はGitにもVercelにも入れず、今のWorkerにのみ保持**する。

Vercelでは安定した Production URL を使う。一個の完全一致オリジンだけ許可するので、毎回URLが変わる Preview をそのまま開いても通話できない。

## 既存 Worker のブラウザ許可を追加

パッチを当てたら `infra/worker/wrangler.toml` の既存の `[vars]` に以下を追記し、例を実際のVercel Production URLに替える。

```toml
WEB_ORIGIN = "https://pico-voice-web.vercel.app"
```

**現在の `*.workers.dev` URL を使う場合は、既存設定の `workers_dev` が `true` であることを確認**。元のテンプレートは `false` なので、管理画面で有効にした場合も、再デプロイでURLを閉じないよう設定ファイルに反映する。カスタムドメインを使っている場合は現在の経路を維持してVercel側の値をそちらに変える。

```bash
cd infra/worker
npm ci
npm test
npx wrangler@4.173.1 deploy
```

同じWorker名、既存のDurable Objectバインディング、既存の秘密変数を維持。新しいWorker・SFU・TURNキーは不要。パッチはブラウザ向けに限定してCORSとWebSocket認証を有効にし、既存のネイティブ経路を維持する。ブラウザから管理APIは呼べない。WebSocketトークンはURLには入れない。

## 初回試験

1. 普段と同じ管理コマンドで、ブラウザ用の未使用招待コードを新しく1つ発行。友達は本番Vercel URLをSafari/Chromeで開き、表示名とコードを入力。
2. スマホとデスクトップで同じ部屋に入ってヘッドホンを着け、声が双方向に聞こえること、ミュートで止まること、退室で参加者が消えることを確認。
3. iPhoneとAndroidをそれぞれ別回線でも試す。音声がブラウザの自動再生制限に当たったら「相手の音声を再生」をタップ。画面ロックやアプリ切り替えで途切れたら、前面に戻って接続し直す。

Vercelへのデプロイ、本番のWorker/SFU、iPhone/Android実機での音声はこの納品時点では未検証。

開発用チェック（実際の設定を壊さない）：
```bash
cd apps/web
npm test
PICO_WORKER_ORIGIN=https://pico-voice.m-k-h11272005.workers.dev npm run build
```
