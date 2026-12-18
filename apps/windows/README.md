# Windows 11 x64 試験版

Win32 と C++/WinRT を OS アダプターに使い、UI・デバイス・資格情報以外の処理は [Rust コア](../../crates/core/) に集約する。[C ABI](../../include/pico.h) のポインターは呼び出し中だけ有効。音声はデバイススレッドから直接渡す。認証情報はローカル端末の [Windows 資格情報マネージャー](https://learn.microsoft.com/windows/win32/api/wincred/nf-wincred-credwritew) に接続先と一体で保存する。

このディレクトリの Windows 用バイナリは開発用 Mac では未ビルド。CI と実機の両方を確認するまでリリース対象外。

## ビルド

Windows 11 x64、Visual Studio 2022 の C++ デスクトップ開発ツールと Windows SDK 10.0.26100、PowerShell 7、Git、CMake、Python 3.13、Rust 1.94.0 MSVC を用意する。VS の x64 Developer PowerShell からリポジトリ直下で実行する。依存ライブラリ取得には HTTPS が必要。

```powershell
$env:RUSTUP_TOOLCHAIN = '1.94.0'
python scripts/deps.py
$base = (Resolve-Path .local/native).Path
$env:OPUS_LIB_DIR = "$base/lib"
$env:DATACHANNEL_LIB_DIR = "$base/lib"
$env:OPUS_LICENSE = "$base/licenses/opus.txt"
$env:RTC_LICENSE = "$base/licenses/rtc.txt"
$env:PATH = "$base/bin;$env:PATH"
cargo test --workspace --locked --features native
./apps/windows/build.ps1
python scripts/smoke_package.py dist/PicoVoice-windows-x64.zip
python benchmarks/evaluate.py P10 dist/PicoVoice-windows-x64.zip
```

依存構築を一度完了すると同じ配置で再利用できる。既存の .local/native があれば、同じコミットに対して構築済みか確認して最初の Python コマンドを省く。ビルドスクリプトは C++ 単体試験、Rust release ビルド、Win32 リンク、アプリ用 DLL とライセンスの梱包を行う。ZIP のスモーク試験（またはビルド内での -Smoke）は認証・デバイスアクセスなしでローカルウィンドウの生成、格納、再表示、未接続時のメディア停止、終了を試験する。-Offline は RTC ライブラリをリンクしない診断用で、ネットワーク通話とリリース判定の対象外。

ZIP 全体をユーザーのローカルフォルダーへ展開して PicoVoice.exe を実行する。MSVC ランタイムがない場合は [Microsoft の x64 再頒布可能パッケージ](https://learn.microsoft.com/cpp/windows/latest-supported-vc-redist) を使う。N エディションにはメディア機能が必要。ローカル試験用 ZIP は未署名。SmartScreen 等の保護を無効化しない。外部配布前にコード署名・タイムスタンプ、ライセンス、完全な DLL 依存関係を確認する。

## 操作と実機試験

1. 初回はヘッドセットを装着し「マイクテスト」でローカル音声を確認。「テスト終了」で解放する。マイク拒否時の案内、デバイス選択、USB の抜去と再接続、スリープ復帰も試す。既定以外で再接続後に ID が変わった場合は一覧を更新し再選択する。
2. 信頼する管理者の HTTPS オリジン、表示名、招待コードを登録。再起動時の復元、登録解除、失効済み招待の拒否を確認。メンバー名以外の認証関連データをスクリーンショット・ログに含めない。
3. 雑談、ゲーム、作業への参加と移動、入退室、別室の音声が漏れないことを Mac と相互に確認。メンバーを選択して音量を変更し、個別ミュート、入出力停止と復帰、トレイ格納中の通話継続を試す。終了はウィンドウの「終了」または通知領域の右クリックから。統計を保存する際はファイルの上書き先を確認する。
4. 「対象を選ぶ」から画面またはアプリを選び、解像度を決める。音声は初期 OFF。ゲーム音はウィンドウ選択後に音声を有効化すると、[選択したプロセスと子プロセス](https://learn.microsoft.com/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/)だけが対象になる。モニター全体の音声と本アプリを含む親プロセスの音声は拒否する。対象外プロセスの音が混入しないことを確認する。
5. 「共有を開始」を押す。視聴者が「視聴」を選ぶまで映像系のスレッドを作らない。視聴ウィンドウはリサイズと最大化が可能。閉じると購読を解除する。発信者が停止するか最後の視聴者が離れたら音声通話だけ残ることを試す。対象の終了、サイズ変更、別 GPU、ハードウェア非対応、保護されたコンテンツ、排他ゲームでの挙動も記録する。
6. [受入試験](../../docs/docs/04_benchmarks.md) B01〜B06 を実施。非視聴者への映像受信ゼロをパケット計測し、WPR/WPA、GPUView またはタスクマネージャーで動画エンジン、トレイ中の負荷、停止後のリソースを確認する。実機の性能値を ZIP サイズや単体試験から推定しない。

## 実装上の制約

- [WASAPI 共有モード](https://learn.microsoft.com/windows/win32/api/audioclient/nf-audioclient-iaudioclient-initialize) のイベント通知を使う。ミキサー側で 48 kHz へ変換し、Rust にはモノラル float を渡す。
- [Windows.Graphics.Capture のウィンドウ選択 API](https://learn.microsoft.com/windows/win32/api/windows.graphics.capture.interop/nf-windows-graphics-capture-interop-igraphicscaptureiteminterop-createforwindow) とモニター選択 API をネイティブメニューから呼ぶ。キャプチャプールは 2 枚。D3D11 で元の縦横比を維持し NV12 に変換する。
- [非同期ハードウェア MFT](https://learn.microsoft.com/windows/win32/medfound/asynchronous-mfts) で H.264 を生成する。視聴は [H.264 デコーダー](https://learn.microsoft.com/windows/win32/medfound/h-264-video-decoder) に DXGI デバイスを関連付け、GPU サーフェス出力のみ描画する。GPU やドライバーが非対応の場合、共有を停止する。ソフトウェア代替は有効化しない。ハードウェア動作とビットストリーム形式は機種ごとに要確認。
- 通話の統計で損失 2% 以上または RTT 150 ms 以上が 2 回連続すると、音声優先のため次の共有開始まで 720p15・750 kbps に下げる暫定制御。映像経路の帯域推定と実機での適応効果は未検証。
- 単体試験は macOS でも `clang++ -std=c++20 -Wall -Wextra -Werror -fsanitize=address,undefined apps/windows/tests/policy.cpp -o /tmp/pico-policy && /tmp/pico-policy` で起動可能。共有対象の検証、アスペクト比、音声の変換、H.264 の境界処理を対象とする。
