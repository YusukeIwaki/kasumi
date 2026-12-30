# アーキテクチャ

## 層

```
 BiDi クライアント (テスト, エージェント)
        │ WebSocket (テキスト)
┌───────▼────────┐
│ kasumi (bin)   │ トランスポートだけ。ソケットを開き、テキストを運ぶ
├────────────────┤
│ kasumi-bidi    │ 翻訳だけ。BiDi の JSON ⇄ Engine のメソッド / Event
├────────────────┤
│ kasumi-engine  │ ブラウザ本体。プロトコルを知らない
├────────────────┤
│ kasumi-js      │ JavaScriptCore の安全なラッパー。unsafe はここだけ
└────────────────┘
```

依存は上から下への一方向。

| クレート | 責務 | 持ち込まないもの |
| --- | --- | --- |
| `kasumi` | CLI、WebSocket サーバー | プロトコルの解釈、ブラウザの状態 |
| `kasumi-bidi` | `Session::handle_message(&str) -> Outcome`。コマンドの検証、エラーコード、購読管理 | ソケット、ブラウザの振る舞い |
| `kasumi-engine` | `Engine`(操作)と `Event`(通知)。ナビゲーション、DOM、スタイル、レイアウト、a11y、描画 | JSON、BiDi の用語、JSC の型 |
| `kasumi-js` | `Context::evaluate` など。JSC の C API を直接叩く | DOM や Web API の知識 |

## プロトコルを差し替えられる理由

操作の入口は `kasumi_engine::Engine` のメソッド、出口は `kasumi_engine::Event` だけ。BiDi はその上の1つのアダプタにすぎない。将来、より効率的なプロトコルや、プロトコルなしのインプロセス API(JNI / C ABI)を足すときは、`kasumi-bidi` と同じ階層にクレートを足す。エンジンは変えない。

テストは BiDi 経由で書くので、BiDi はなくならない前提でよい。ただし「BiDi のテストでしか保証されない振る舞い」をエンジンではなく BiDi 層に書いてしまうと、他のアダプタで失われる。振る舞いはエンジンに置く。

## スレッドモデル

エンジンの状態はすべて専用スレッド(`kasumi-engine`)が持つ。`Engine` はそのスレッドへのチャネルを包んだハンドルで、`Clone + Send`。JSC のコンテキストはスレッドをまたげないので、この形が前提になる。

現状のエンジンスレッドは要求を順に処理するだけのループで、ナビゲーション中のネットワーク I/O もこのスレッドでブロッキングで行う(`net/http.rs`)。タイマー、ネットワーク、Promise のジョブキューを扱うイベントループは未設計(issue 参照)。

## 現在の実装範囲

BiDi:

- `session.status` / `session.new` / `session.end` / `session.subscribe` / `session.unsubscribe`
- `browser.close`
- `browsingContext.create` / `browsingContext.getTree` / `browsingContext.close`
- `browsingContext.navigate`(`http:` と `about:blank` のみ。リダイレクト、cookie、HTTPS、圧縮は未対応。取得した本文はまだ解釈しない)
- `script.evaluate`(プリミティブの直列化のみ。`awaitPromise` は未対応)
- イベント: `browsingContext.contextCreated` / `browsingContext.contextDestroyed` / `navigationStarted` / `navigationFailed` / `domContentLoaded` / `load`

イベントは今のところコマンドへの応答の直後にしか送られない(非同期に起きるイベントがまだ無いため)。

## kasumi: 拡張

標準の BiDi に無い機能は `kasumi:` プレフィックスのモジュールに置く。

| コマンド | 状態 | 内容 |
| --- | --- | --- |
| `kasumi:accessibility.getTree` | 未実装(テストが期待する形は決まっている) | `{ context }` → `{ root: AXNode }` |

`AXNode` は `{ role, name?, value?, properties?, children? }`。`role` は Chromium の内部ロール名(`RootWebArea`, `StaticText`, `heading` …)。無視されるノードは含めない。定義は `tests/support/a11y.ts`。

## 決めてある前提

- ビューポートは 1280x1024、デバイスピクセル比 1。
- `browsingContext.captureScreenshot` はビューポート全体の PNG を返す。縮小とぼかしは比較する側が行う。
- エンジン内部のモジュール分割(net, html, dom, css, layout, a11y, paint)は、最初の実装が入るときに `kasumi-engine/src/` のモジュールとして作る。クレートに分けるのはビルド時間や組み込みの都合で必要になってから。

## JavaScriptCore のリンク

`crates/kasumi-js/build.rs` が決める。macOS / iOS はシステムのフレームワーク、Linux は `pkg-config` で `javascriptcoregtk-4.1`。それ以外(Android など)は `KASUMI_JSC_LIB_DIR` で自前ビルドを指す。

## テストの種類

| 場所 | 何を確かめるか |
| --- | --- |
| `tests/bidi/` | BiDi コマンド・イベント単体の振る舞い |
| `tests/golden/` | 各フィクスチャを開いた直後の a11y ツリーと画像が Chromium と一致するか |
| `tests/scenarios/` | エージェントの一連の操作(開く → 探す → クリック → 遷移先を見る)が通るか |
| `tests/support/*.test.ts` | 比較ロジック自体 |
