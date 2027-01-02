# kasumi — エージェント向けルール

kasumi は AI エージェントが使うための超軽量ブラウザエンジン。Rust でフルスクラッチ、JS は JavaScriptCore、操作は WebDriver BiDi。

## ゴールと非ゴール

- ゴール: AI エージェントが、React / Next.js などで作られた普通の Web サイトを、**少ないやり取りで読んで操作できる**こと。アクセシビリティツリーから余計なものを削いで ref を振ったスナップショットを渡し、ref で操作を受ける(Browser Use や Playwright MCP がしていることを、ブラウザ自身が持つ)。
- その土台として、**Chromium と同じアクセシビリティツリー**と、**なんとなく同じ見た目**(1280x1024 を 320x256 に縮めてぼかした程度)が得られること。Chromium 互換は目的ではなく、「何が正解か」を決めるための基準。
- ゴール: BiDi に限らず、エージェント向けのプロトコル(MCP など)からも同じ操作ができること。WebDriver BiDi は今の入口で、テストはこれで書く。
- ゴール: CLI と Android (JNI) に組み込める小ささ。バイナリサイズ・メモリ・起動時間は機能と同じ重みで扱う。
- ゴール: 1 つの BiDi セッションで 300 の BrowsingContext を並列に動かせること。コンテキストごとのメモリと、1 つのコンテキストが他を止めないことを設計の前提にする。`bun tools/many-contexts.ts` で測れる。
- 非ゴール: ピクセル精度のレイアウト、60fps、GPU、Canvas/WebGL、地図やゲーム、人間向けの UI。
- 何を作る範囲とし、何を作らないかは `docs/features.md`(機能一覧)が決める。Lightpanda や Servo との違いと、機能を足すか迷ったときの原則もそこにある。
- 優先順位: アクセシビリティツリーに現れるもの(ロール、名前、状態、それを変える操作)を先に実装する。ツリーに現れないものは後回しでよく、見られる瞬間(スクリーンショットなど)まで取得も計算もしない(画像はふだん読み込まない)。段ごとの順番は `docs/features.md` の「優先順位」。スクロールは文書全体だけ(#120): ビューポートは `scrollTo` や `scrollIntoView` で動くが、ビューポートの外もスクロールせずにそのままクリックできる。

## 正しさの基準

1. Chromium の実挙動。ゴールデン(`fixtures/*/golden/`)がその記録。
2. 仕様(HTML, CSS, DOM, HTML-AAM / AccName, WebDriver BiDi)。
3. どちらでも決まらないことは推測で実装せず、issue に書いて `needs-human` を付ける。

## 進め方

- 作業は issue 起点。issue の完了条件を満たしたら、コミットメッセージに `Closes #n` を書いて閉じる。途中経過や関連する変更は `Refs #n` を付ける。1 issue を 1 コミットや 1 PR に収めることにはこだわらない。
- **issue を閉じるコミットで `docs/features.md` を更新する。** 閉じた issue の番号を一覧から消し、該当する行の記号(✅ / 🟡 / ⬜)を閉じたあとの状態に直す。一覧に残る番号は、開いている issue だけにする。issue を作ったときは、該当する行に番号を書く(足りない点を、issue 番号なしで一覧に残さない)。該当する行が無い機能は範囲の外なので、実装せずに `needs-human`(行を足す・「対象外」を外すのは人間の判断)。
- 基本は main に直接 push する。push の前に「コマンド」の検査をすべて通す。
- PR にするのは、CI で回帰を確かめてからでないと怖い変更(広い範囲に効くリファクタ、正規化や比較方法の変更、ビルドや CI の変更など)だけ。スキルにある「PR」は、それ以外では「main へのコミット」と読み替える。
- 振る舞いは先にテストで定義する。ページの見え方は**フィクスチャ+ゴールデン**、プロトコルの振る舞いは **BiDi テスト**。
- 作業の型はスキルにある。該当するものを読んでから始める。

  | やること | スキル |
  | --- | --- |
  | 「◯◯みたいなサイトを見れるようにして」と頼まれた | `site-goal` |
  | フィクスチャやゴールデンを作る・更新する | `fixture` |
  | 一連の操作(クリックして遷移、など)を通す | `tests/scenarios/` にシナリオテストを書く |
  | `kind:capability` の issue を実装する | `implement-capability` |
  | BiDi のコマンド・イベントを追加する | `bidi-command` |
  | スクリプトから見える Web API を追加する | `web-api` |

- 機能の範囲と状態は `docs/features.md`、ゴールデンの形式は `docs/golden.md`、Chromium の a11y ツリーの癖は `docs/chromium-a11y.md`。開発の手順は `docs/development.md`。コードと食い違ったらコードが正で、同じ PR でドキュメントを直す。
- **設計は 2 つの文書にある。実装の前に読み、実装と同じコミットで直す。**
  - `docs/protocol.md`: エンジンの外(トランスポート、BiDi の翻訳、`Engine` との境界)。`kasumi` / `kasumi-bidi`、`Engine` の公開メソッドや `Event` に触るとき。
  - `docs/engine.md`: エンジンの中(イベントループ、ナビゲーション、スクリプト、スタイル、レイアウトなど)。`kasumi-engine` / `kasumi-js` / `kasumi-tls` に触るとき。
  - どちらも**あるべき形**を書く。コードがまだそうなっていないところは「未実装」とあり、末尾の「あるべき形と現状の差」に並ぶ。新しいコードはあるべき形に沿って書き、差を埋めたらその記述を消す。あるべき形そのものを変える(層やモジュールの分け方、持ち物の関係)のは設計の変更なので `needs-human`。
  - 言葉は `docs/engine.md` の「言葉」の表に従う。BrowsingContext、user context、Document、Window、realm など、ブラウザと自動化ツールで通じる名前をそのままの意味で使い、同じものに別の名前を付けない(文書でも、型名でも)。
- `README.md` に書くのは、他との違いと最初の一歩(Getting Started)だけ。機能の細部、制限、計測値、開発の手順は `docs/` に書く。
- リサーチノートはすべて `docs/profiling_notes.md` にまとめる。調査ごとにファイルを新設せず、調査条件、再現手順、計測結果、考察を同ファイルに追記する。設計や機能の説明からは該当する節にリンクする。
- issue の範囲外で不足や不具合を見つけたら、その場で直さず issue を作る。
- 人間の判断が要るとき(依存の追加、仕様で決まらない挙動、設計の変更、ゴールの解釈)は、issue に選択肢と推奨を書いて `needs-human` を付け、そこで止まる。
- 自分を再起動・巡回させる仕組み(ループスクリプト、オーケストレーション、自動で次の issue を拾うワークフロー)は作らない。次に何をやるかは人間が決める。

## 不変条件

- `kasumi-engine` はプロトコルを知らない。JSON、BiDi の用語、ソケットを持ち込まない。エージェント向けの機能(スナップショット、ref での操作、待つこと)もエンジンに置き、BiDi の層には書かない。
- `unsafe` は、外部のライブラリや OS を包む専用のクレート(`kasumi-js`、接続と TLS 用の `kasumi-tls`)の中だけに書く。JavaScriptCore や OS の型をその外に出さない。
- エンジンスレッドでブロックしない。通信を待つ処理は、要求を出して `runtime.rs` のイベントループに戻り、応答が届いたときに続きを進める。
- エンジン本体(HTML, DOM, CSS, レイアウト, a11y, 描画, BiDi)と、その土台(圧縮の展開、文字コード、画像のデコード、Unicode データ)は自作する。TLS は OS が提供する実装を使う(同梱しない)。
- 外部クレートは `serde_json`(`kasumi-bidi` だけ)と `tungstenite`(`kasumi` だけ。#50 で自作に置き換えるまで)の 2 つ。`kasumi-engine` より下には入れない。追加は、release バイナリの増分を添えて `needs-human`。経緯と個別の方針は `docs/protocol.md` の「外部クレート」と `docs/engine.md` の「自作するものと借りるもの」。
- テストは Bun から BiDi クライアント経由で書く(`tests/`)。Rust の `#[test]` は原則書かない。
- テストは外部ネットワークに出ない。相手は `fixtures/` を配信するローカルの Bun サーバーだけ。
- ゴールデンは `bun run golden` だけが書く。手で編集しない。
- `fixture.json` の期待は `failing` → `pass` の一方向。通すために `pass` を `failing` に戻したり `imageThreshold` を緩めたりしない。必要だと思ったら `needs-human`。
- フィクスチャは要素技術の再現であって、実サイトの文章・画像・コードの複製ではない。
- 警告ゼロを保つ: `cargo clippy --all-targets -- -D warnings`、`cargo fmt`、`bun run typecheck`。

## コマンド

```sh
bun install
bun run test                       # cargo build してから全テスト
bun test tests/bidi/script.test.ts # 1 ファイルだけ(先に cargo build)
bun run golden <fixture>           # Chromium からゴールデンを採取(KASUMI_CHROME でパス指定)
```

Linux では `libjavascriptcoregtk-4.1-dev`、`libssl-dev`、`pkg-config` が必要。テストは `openssl` コマンドで証明書を作る。

## 言葉

ドキュメントと issue は日本語。コード、コメント、コミットメッセージは英語。
