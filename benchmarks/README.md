# 性能計測

[受入基準](../docs/docs/04_benchmarks.md)を OS ごとに適用する。ここで出力する PASS は入力された一条件の数値判定に限る。通話成立、音質、OS 間の互換、同条件の再現、計測漏れの有無は別に確認する。テスト用の入力は性能の証拠に使わない。

## 計測前の準備

1. リポジトリのルートで 64 bit Python 3.10 以降を使う。追加パッケージは不要。Windows では以下の `python3` を `py -3` に読み替える。
2. `python3 -m unittest discover -s benchmarks -v` を実行する。自分自身とテスト用子プロセスで CPU 時間と子の列挙も検査する。Windows の計測器は [PROCESS_MEMORY_COUNTERS_EX2](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex2) 対応の Windows 11 22H2 ＋ 2023 年 9 月以降の累積更新を対象とする。未対応機では別指標への置換を避け未判定とする。
3. `benchmarks/conditions.example.json` を測定対象ごとに複製し全項目を埋める。build は Pico の release ビルド識別子 / Discord 安定版バージョン等、machine は匿名の同一実機識別子、gpu には VRAM、drivers には音声と GPU のドライバ、audio は入出力とサンプルレート、voice_processing は AEC / ノイズ処理などを含める。background は常駐ソフトや同時負荷、input は入力音源とレベル、workload は人数・同時話者数・画面状態・コーデック・キャッシュ条件等を明記。電源・回線・音源・周辺機器を統一し、比較する JSON は build と voice_processing 以外を一致させる。秘密値、ホスト名、IP、招待、発話内容は入れない。
4. 対象を起動してシナリオを開始する。アクティビティモニタかタスクマネージャーで親 PID を確認する。別アプリやランチャーの PID を避ける。以下の数値を実 PID に差し替える。対象アプリは順番に測る。

```sh
python3 benchmarks/measure.py sample --app discord --pid 1234 --scenario vc5 --conditions discord.json --out benchmarks/results/discord-5
python3 benchmarks/measure.py sample --app pico --pid 5678 --scenario vc5 --conditions pico.json --out benchmarks/results/pico-5
python3 benchmarks/measure.py compare benchmarks/results/pico-5 --discord benchmarks/results/discord-5 > benchmarks/results/pico-5/comparison.md
```

各試行の最初に 120 秒待機し、1 秒間隔で 300 点を取り、これを 3 回繰り返す。処理中は参加・発話状態を維持する。新規ディレクトリに全試料 samples.csv、起動引数と条件 environment.json、要約 summary.md が残る。再現時は PID と保存先を更新する。途中終了した試行は保管し、別名でやり直す。短時間の PoC は `--app poc --scenario smoke --warmup 1 --seconds 10 --trials 1` とし、ゲートに使わない。

- Mac は SDK の libproc.h / sys/resource.h の proc_listpids と proc_pid_rusage で物理フットプリントと RSS を取得し、Mach tick は mach_timebase_info で秒に直す。Windows は [Tool Help](https://learn.microsoft.com/en-us/windows/win32/api/tlhelp32/ns-tlhelp32-processentry32w) と [PSAPI](https://learn.microsoft.com/en-us/windows/win32/api/psapi/nf-psapi-getprocessmemoryinfo) で private working set と private bytes を取得する。各 OS で前者が memory_bytes、後者が secondary_bytes。
- 親子を再帰集計する。CPU は対象全体の user + system の差分 ÷ 実経過秒 × 100 を単一コア換算とし、全論理 CPU 数で割って正規化する。平均は実経過時間で加重。p95 は小さい順の ceil(0.95 × n) 番目。RAM は試行ごとの p95 の最大を使う。P02 は両アプリのこの値から比率を求める。
- 取得不能時は中断する。PID の入れ替わりや子の増減、間隔の 100 ms 超のずれがある試行は比較から除外する。サンプル間で完結する短命の子、親から独立した補助プロセス、共有サービスは捕捉できない。Instruments の System Trace / Windows Performance Recorder 等と突き合わせ、アプリ起因の別プロセスが抜けていれば未判定として補完・再計測する。GPU 使用率・VRAM・通信量・OS 音声サービス増分は同じ時間帯と VC なしの両方で別途取得し、結果ディレクトリに添付する。
- compare は P01〜P04 のみ対象。P02 の Discord 未指定時は相対条件を合格にしない。FAIL / BLOCKED または入力不備では終了コードが非ゼロになる。

## 実機シナリオ

| ID | 手順 |
|---|---|
| B01 | 認証済みで退出したまま idle-visible と idle-hidden をそれぞれ測る。P01 は両方で 15 MiB 以下。 |
| B02 | vc2 / vc5 / vc10 で無音と複数話者の各条件を反復。ミュートで無音を代用しない。録音・映像 OFF。Discord と Pico、参考に `--app mumble` を各条件で測る。P02 は 50 MiB 以下かつ Discord の 10% 以下、P03 は 75 MiB 以下、P04 は 1% 以下。ヘッドセットとスピーカーで音切れ・エコー・クリップも別途確認する。 |
| B03 | share で 1080p30 を 1 人配信し、視聴者 1 / 4 / 9 人、共有音声 ON / OFF を試す。送信側・視聴側・未購読端末で時刻を揃える。受信表示時刻、映像パケットの受信量、デコード数、GPU リソースを採取。全員視聴停止時の送信停止、再視聴時の先頭キーフレームも確認する。 |
| B04 | game で同じ保存地点・設定・走行条件を使う。VC なし、Discord、Pico の順を交替し各 5 回、同じ区間の全フレーム時間を PresentMon / Metal System Trace 等から抽出する。 |
| B05 | endurance に `--seconds 7200 --trials 1` を追加。5 人で 2 時間、共有開始・停止を 20 回。各時刻・メモリ・資源数・聴感を記録し、右肩上がりの増加や異常終了がないか、退出で全ワーカーを回収するか確認する。 |
| B06 | network で別 NAT、UDP 制限と TURN、1〜3% 損失、ジッタ、切断と復帰を個別に試し、ミュートと退出状態を確認する。P06 は正常回線（RTT 50 ms 以下、損失 0.1% 以下）で同一時計の計測器を用い、送信側入力のパルスから相手側出力までの時間差を記録。RTT の半分は使わない。 |

## 外部で取得した値と配布物

実測 CSV と条件・収集コマンドを同じ結果ディレクトリに保存し、`python3 benchmarks/evaluate.py P05 frames.csv > game.md` のように実行する。入力は UTF-8、ヘッダーあり。計測器の誤差が大きい場合は合格にしない。

| ID | 入力 | 集計 |
|---|---|---|
| P05 | `app,trial,frame_ms` 各行 1 フレーム。app は off / discord / pico、trial は 1〜5 | 各試行の平均 FPS は 1000 ÷ 平均 ms。1% low は時間の長い上位 1%（切り上げ）の平均 ms から同様に算出。各指標の試行中央値を比較し、どちらも低下 1% 以内。各モードで中央値からの最大相対偏差が 1% 超なら誤差過大として再測定。 |
| P06 | `ms` 片道の実測値 | p95 が 150 ms 以下。 |
| P07 | `ms` 起動要求から初回 UI 操作が実際に処理されるまで 10 回 | p95 が 1000 ms 以下。ウィンドウ生成だけでは不足。 |
| P08 | `ms` 正常回線の 1080p30 受信フレーム間隔。欠落区間も含める | p95 が 67 ms 以下。解像度と実際の配信 FPS も別途確認する。 |
| P09 | `unwatched_bytes,unwatched_decode_frames,released_ms,active_resources` 各行 1 停止 | 未購読中の映像受信バイト数・復号フレーム数が 0。停止指示から 60000 ms 以内に映像資源が解放され、60 秒後の残数が 0。未観測の値を 0 と記入しない。 |
| P10 | `python3 benchmarks/evaluate.py P10 path/to/app.zip` | OS ごとに必要 DLL 等を含む圧縮配布物で 20 MiB 以下。内容の過不足と起動可否は展開後に別途確認する。 |
