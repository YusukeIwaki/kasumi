# kasumi — エージェント向けルール

kasumi は AI エージェントが使うための超軽量ブラウザエンジン。Rust でフルスクラッチ、JS は JavaScriptCore、操作は WebDriver BiDi。

## ゴールと非ゴール

- ゴール: React / Next.js などで作られた普通の Web サイトを開いて操作でき、**Chromium と同じアクセシビリティツリー**と、**なんとなく同じ見た目**(1280x1024 を 320x256 に縮めてぼかした程度)が得られること。
- ゴール: CLI と Android (JNI) に組み込める小ささ。バイナリサイズ・メモリ・起動時間は機能と同じ重みで扱う。
- 非ゴール: ピクセル精度のレイアウト、60fps、GPU、Canvas/WebGL、地図やゲーム、人間向けの UI。

## 正しさの基準

1. Chromium の実挙動。ゴールデン(`fixtures/*/golden/`)がその記録。
2. 仕様(HTML, CSS, DOM, HTML-AAM / AccName, WebDriver BiDi)。
3. どちらでも決まらないことは推測で実装せず、issue に書いて `needs-human` を付ける。

## 進め方

- 作業は issue 起点。1 issue = 1 まとまりの変更。issue の完了条件を満たしたら終わり。
- 最初のベースができるまでは PR を経由せず、main に直接 push する(コミットメッセージに `Closes #n`)。push の前に「コマンド」の検査をすべて通す。スキルにある「PR」は、当面「main へのコミット」と読み替える。PR 運用に戻す時期は人間が決める。
- 振る舞いは先にテストで定義する。ページの見え方は**フィクスチャ+ゴールデン**、プロトコルの振る舞いは **BiDi テスト**。
- 作業の型はスキルにある。該当するものを読んでから始める。

  | やること | スキル |
  | --- | --- |
  | 「◯◯みたいなサイトを見れるようにして」と頼まれた | `site-goal` |
  | フィクスチャやゴールデンを作る・更新する | `fixture` |
  | `kind:capability` の issue を実装する | `implement-capability` |
  | BiDi のコマンド・イベントを追加する | `bidi-command` |

- 設計は `docs/architecture.md`、ゴールデンの形式は `docs/golden.md`。コードと食い違ったらコードが正で、同じ PR でドキュメントを直す。
- issue の範囲外で不足や不具合を見つけたら、その場で直さず issue を作る。
- 人間の判断が要るとき(依存の追加、仕様で決まらない挙動、設計の変更、ゴールの解釈)は、issue に選択肢と推奨を書いて `needs-human` を付け、そこで止まる。
- 自分を再起動・巡回させる仕組み(ループスクリプト、オーケストレーション、自動で次の issue を拾うワークフロー)は作らない。次に何をやるかは人間が決める。

## 不変条件

- `kasumi-engine` はプロトコルを知らない。JSON、BiDi の用語、ソケットを持ち込まない。
- `unsafe` と JavaScriptCore の型は `kasumi-js` の外に出さない。
- 外部クレートの追加は `needs-human`。エンジン本体(HTML, DOM, CSS, レイアウト, a11y, 描画, BiDi)は自作する。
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

Linux では `libjavascriptcoregtk-4.1-dev` と `pkg-config` が必要。

## 言葉

ドキュメントと issue は日本語。コード、コメント、コミットメッセージは英語。
