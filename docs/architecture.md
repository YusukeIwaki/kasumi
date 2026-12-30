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
| `kasumi-js` | `Context::evaluate` とホスト関数の登録。JSC の C API を直接叩く | DOM や Web API の知識 |

## プロトコルを差し替えられる理由

操作の入口は `kasumi_engine::Engine` のメソッド、出口は `kasumi_engine::Event` だけ。BiDi はその上の1つのアダプタにすぎない。将来、より効率的なプロトコルや、プロトコルなしのインプロセス API(JNI / C ABI)を足すときは、`kasumi-bidi` と同じ階層にクレートを足す。エンジンは変えない。

テストは BiDi 経由で書くので、BiDi はなくならない前提でよい。ただし「BiDi のテストでしか保証されない振る舞い」をエンジンではなく BiDi 層に書いてしまうと、他のアダプタで失われる。振る舞いはエンジンに置く。

## 並列と I/O

目標は、1 つの BiDi セッションで 300 の BrowsingContext を並列に動かすこと。そのために決めてあること(#4):

- **エンジンスレッドは複数にできる形にする。** コンテキストはどれか 1 本のエンジンスレッドに属し、そのスレッドがイベントループ、DOM、スクリプトを持つ。スレッドをまたぐ共有状態は持たない。今は 1 本だけで、`Engine` はそのスレッドへのチャネルを包んだハンドル(`Clone + Send`)。
- **スレッド内では JavaScriptCore の VM を共有する。** コンテキストごとに VM を作ると 1 つあたり約 1.7 MB かかる。同じスレッドのコンテキストが 1 つの VM(ヒープ、コンパイル済みコード、GC)を共有し、グローバルオブジェクトだけを別にすると、約 0.5 MB になる。コンテキスト同士は互いのオブジェクトを見られない。
- **解放したレルムは、まとめて回収する。** JSC のタイマー駆動の GC はランループが無いと動かないので、解放したコンテキストの数が生きている数の 1/4 を超えたら同期的に回収する(`kasumi-js` の `Drop`)。毎回回収すると、300 コンテキストではナビゲーションごとに 60 ms かかる。
- **ネットワークはノンブロッキング I/O にする(Linux と Android は epoll、macOS / iOS は Network.framework。「TLS」の節を参照)。** WebSocket のように開いたままの接続が多数あっても、スレッドを占有しないため。1 ホストあたりの同時接続は 6 本に制限する。まだ未実装で、今はナビゲーション中の通信をエンジンスレッドでブロッキングで行っている(`net/http.rs`)。
- **エンジンスレッドはイベントループになっている。** 要求か、いちばん早いタイマーの期限のどちらかを待つ。`setTimeout` / `setInterval` / `requestAnimationFrame`(約 1 fps)は実装済み。ソケットの待ち合わせはまだ入っていないので、ナビゲーション中は他のコンテキストのタイマーも遅れる。
- **時間は実時間で進める。** タイマーを先送りする仮想時計は使わない。ポーリングするページが、待ち時間なしでサーバーを叩き続けることになるため。
- **`wait: "complete"` は仕様どおり `load` で返す。** Chrome と Firefox の BiDi も同じ。「通信が落ち着くまで待つ」(Puppeteer の `networkidle0` など)は BiDi の機能ではなく、クライアントが `network.*` イベントで未完了のリクエストを数えて実現している。kasumi は独自の待機コマンドを作らず、`network.beforeRequestSent` / `responseCompleted` / `fetchError` を仕様どおりに送ることで、既存のクライアントの待ち方がそのまま働くようにする。

## 現在の実装範囲

BiDi:

- `session.status` / `session.new` / `session.end` / `session.subscribe` / `session.unsubscribe`
- `browser.close`
- `browsingContext.create` / `browsingContext.getTree` / `browsingContext.close`
- `browsingContext.captureScreenshot`(ビューポート全体の PNG。`clip` や `origin` などの引数は未対応)
- `browsingContext.navigate`(`http:` と `about:blank` のみ。リダイレクト、cookie、HTTPS、圧縮は未対応。本文は UTF-8 の HTML として解釈する)
- `script.evaluate`(ページの DOM にアクセスできる。直列化はプリミティブのみ。`awaitPromise` は未対応)
- イベント: `browsingContext.contextCreated` / `browsingContext.contextDestroyed` / `navigationStarted` / `navigationFailed` / `domContentLoaded` / `load`

イベントは今のところコマンドへの応答の直後にしか送られない(非同期に起きるイベントがまだ無いため)。

## kasumi: 拡張

標準の BiDi に無い機能は `kasumi:` プレフィックスのモジュールに置く。

| コマンド | 状態 | 内容 |
| --- | --- | --- |
| `kasumi:accessibility.getTree` | 実装済み | `{ context }` → `{ root: AXNode }` |

`AXNode` は `{ role, name?, value?, properties?, children? }`。`role` は Chromium の内部ロール名(`RootWebArea`, `StaticText`, `heading` …)。無視されるノードは含めない。定義は `tests/support/a11y.ts`。

## 決めてある前提

- ビューポートは 1280x1024、デバイスピクセル比 1。
- `browsingContext.captureScreenshot` はビューポート全体の PNG を返す。縮小とぼかしは比較する側が行う。
- エンジン内部のモジュール分割(net, html, dom, css, layout, a11y, paint)は、最初の実装が入るときに `kasumi-engine/src/` のモジュールとして作る。今あるのは `net`(URL、HTTP)、`html`(トークナイザ、ツリー構築、直列化)、`dom`(アリーナ上のノード木)、`css`(パーサ、セレクタ、メディアクエリ)、`style`(カスケード)、`a11y`、`js`(スクリプトとの橋渡し)、`layout`、`paint`。クレートに分けるのはビルド時間や組み込みの都合で必要になってから。

## TLS

TLS は OS が提供する実装を使う(#2 のうち TLS についての決定)。JavaScriptCore と同じく、同梱せずに借りる。

| 環境 | 使うもの | 接続を持つのは |
| --- | --- | --- |
| Linux | システムの OpenSSL(libssl) | kasumi(epoll) |
| macOS / iOS | Network.framework | OS(完了の通知だけを受け取る) |
| Android | Java の `SSLEngine` を JNI 経由で使う(NDK には TLS の C API が無い) | kasumi(epoll) |

- macOS / iOS で Secure Transport を使わないのは、TLS 1.2 までしか対応せず、非推奨だから。Network.framework は TLS だけを切り出して使えず、TCP の接続ごと OS が持つ。
- そのため、エンジンから見えるインターフェースは「暗号化と復号」ではなく**接続**の単位にする: 開く、読む、書く、閉じる、そして「読めるようになった」「書けるようになった」「閉じた」の通知。平文の HTTP も同じインターフェースを通る。HTTP の状態機械はこの上に載り、OS の違いを知らない。
- Linux と Android では、その裏でソケットをイベントループ(epoll)に載せる。macOS / iOS では Network.framework のコールバックをエンジンスレッドへの通知に変換する。
- FFI は `kasumi-js` と同じ形で、専用のクレート(`kasumi-tls`)に閉じ込める。
- 証明書の検証は OS の証明書ストアに従う。OS に登録された独自のルート証明書もそのまま信頼される。
- クライアント証明書は、ファイルで渡す方法と、OS の証明書ストアにあるものを使う方法の両方を、同じ仕組みの上に載せられる。
- OS ごとに対応する暗号やエラーの出方が違うので、テストは各 OS で走らせる必要がある。

## JavaScriptCore のリンク

`crates/kasumi-js/build.rs` が決める。macOS / iOS はシステムのフレームワーク、Linux は `pkg-config` で `javascriptcoregtk-4.1`。それ以外(Android など)は `KASUMI_JSC_LIB_DIR` で自前ビルドを指す。

## レイアウトと描画

`browsingContext.captureScreenshot` が呼ばれたときだけ、スタイル計算 → レイアウト → 描画 → PNG 化を最初から行う。結果は保持しない。

- `layout.rs`: 出力は塗りつぶす矩形の列。各ボックスは自分の枠の左上を原点に矩形を作り、親が配置する。
  - ブロックとインラインのフロー(幅の決定、余白の相殺、自動マージン、行の折り返し、`min-` / `max-` の寸法)
  - flex コンテナ(伸縮、折り返し、主軸と交差軸の揃え、`gap`、自動マージン、縦方向)
  - 表の自動レイアウト(列幅は中身から決め、幅の指定があれば比例配分。`border-collapse`、`border-spacing`、`caption`、`colspan`)
  - `position: relative` / `absolute` / `fixed`
  - float は簡易版。フロートを現在位置の左右に置き、同じコンテナ直下の行を短くする。後続のブロックの中の行は短くならない
  - フォーム部品は Chromium の既定寸法を持つ置換要素として扱い、値やチェックの有無を塗り分ける
  - grid、`z-index`、`vertical-align`、`rowspan`、スクロールは未実装
- **文字はグリフとして描かない。** 単語ごとに、文字種ごとの平均字幅(Chromium で実測した値)から幅を決め、x ハイトの帯を文字色の半透明で塗る。縮小してぼかすと、文字のある場所と濃さが Chromium とおおよそ合う。フォントファイルは読まない。
- 画像はまだデコードしない。寸法だけ確保して灰色で塗る。
- `paint.rs`: 矩形を RGB のキャンバスに重ね、PNG にする。圧縮は固定ハフマン符号と同一バイトの連続だけの簡易な DEFLATE で、白い面の多い画面なら数十〜百 KB 程度になる。

レイアウトの調整には `bun tools/image-scores.ts [fixture...]` が使える。各ページのスコアを出し、`*.actual.png` を残す。

## スクリプトと DOM

スクリプトから見える Web API(Node、Element、イベント、URL など)は、**JavaScript で書いたプレリュード**(`crates/kasumi-engine/src/js/prelude.js`)が実装している。プレリュードはエンジンを 1 つのホスト関数だけで呼ぶ。引数は操作名とプリミティブ値で、ノードは数値の id として行き来する(`js/mod.rs` の `call`)。

```
ページのスクリプト ──▶ prelude.js (API の形、イベントの伝播、ラッパーの同一性)
                          │ host("setAttribute", 12, "class", "x")
                          ▼
                     js/mod.rs (DOM の木の読み書き、セレクタ照合、HTML のパースと直列化)
```

- FFI が 1 関数で済むので、`unsafe` は `kasumi-js` の中の小さな範囲に収まる。インターフェースごとに JSC のクラスを定義しない。
- API の形(プロパティ、既定値、例外の種類)は JS 側、木の整合性(循環の禁止など)は Rust 側が守る。
- ラッパーは id ごとに 1 つを `Map` で保持する。ドキュメントが生きている間は解放されない(レルムはナビゲーションごとに作り直す)。
- 呼び出しごとに文字列の受け渡しがあるので速くはない。60fps を狙わない前提での選択。遅さが問題になったら、よく使う操作から専用の経路に置き換える。
- エンジンからスクリプトへの通知(`DOMContentLoaded`、`load`、`readyState`)は、プレリュードが公開する `__kasumi` を評価して行う。

パーサは `</script>` ごとに止まり、その時点までの木に対してスクリプトを実行する(`runtime.rs` の `load_document`)。外部スクリプトと `defer` に対応。`async` は `defer` と同じ扱い、`type="module"` は未対応。タイマーは実時間で動く。`script.evaluate` の `awaitPromise` はまだ無い。

## テストの種類

| 場所 | 何を確かめるか |
| --- | --- |
| `tests/bidi/` | BiDi コマンド・イベント単体の振る舞い |
| `tests/golden/` | 各フィクスチャを開いた直後の a11y ツリーと画像が Chromium と一致するか |
| `tests/scenarios/` | エージェントの一連の操作(開く → 探す → クリック → 遷移先を見る)が通るか |
| `tests/support/*.test.ts` | 比較ロジック自体 |

## ページを開いてから a11y ツリーが出るまで

1. `net::http` が本文を取得する。
2. `html` がトークン列にし、ツリー構築で `dom::Document` を作る。HTML Standard §13.2 のサブセットで、未対応の範囲は `html/mod.rs` の冒頭に列挙してある。
3. `style` 要素と `<link rel="stylesheet">`(`@import` を含む)を取得して `css` がパースする。
4. `style::compute` が UA スタイルシートと合わせてカスケードし、要素ごとの算出値を出す。算出しているのは、a11y とレイアウトが使うプロパティだけ(`display`、`visibility`、フォントの大きさと太さ、色、背景色、余白、枠線、幅と高さなど)。
5. `a11y::build` が DOM と算出値から `AxNode` の木を作る。ロールは Chromium の内部ロール名。

レイアウトがまだ無いので、テキストの行は `display` から近似している(`a11y/text.rs`)。ブロックレベルの箱の開始と終了を行の区切りとみなし、空白の畳み込みと行頭・行末の空白の除去を行う。

スタイルは `kasumi:accessibility.getTree` のたびに計算し直す(キャッシュは無い)。要素数 × ルール数の総当たりなので、大きなページで遅くなったら索引を入れる。

Chromium の a11y ツリーについて実験で分かった規則は `docs/chromium-a11y.md` にまとめてある。

## レイアウトと描画

`browsingContext.captureScreenshot` が呼ばれたときだけ、スタイル計算 → レイアウト → 描画 → PNG 化を最初から行う。結果は保持しない。

- `layout.rs`: 出力は塗りつぶす矩形の列。各ボックスは自分の枠の左上を原点に矩形を作り、親が配置する。
  - ブロックとインラインのフロー(幅の決定、余白の相殺、自動マージン、行の折り返し、`min-` / `max-` の寸法)
  - flex コンテナ(伸縮、折り返し、主軸と交差軸の揃え、`gap`、自動マージン、縦方向)
  - 表の自動レイアウト(列幅は中身から決め、幅の指定があれば比例配分。`border-collapse`、`border-spacing`、`caption`、`colspan`)
  - `position: relative` / `absolute` / `fixed`
  - float は簡易版。フロートを現在位置の左右に置き、同じコンテナ直下の行を短くする。後続のブロックの中の行は短くならない
  - フォーム部品は Chromium の既定寸法を持つ置換要素として扱い、値やチェックの有無を塗り分ける
  - grid、`z-index`、`vertical-align`、`rowspan`、スクロールは未実装
- **文字はグリフとして描かない。** 単語ごとに、文字種ごとの平均字幅(Chromium で実測した値)から幅を決め、x ハイトの帯を文字色の半透明で塗る。縮小してぼかすと、文字のある場所と濃さが Chromium とおおよそ合う。フォントファイルは読まない。
- 画像はまだデコードしない。寸法だけ確保して灰色で塗る。
- `paint.rs`: 矩形を RGB のキャンバスに重ね、PNG にする。圧縮は固定ハフマン符号と同一バイトの連続だけの簡易な DEFLATE で、白い面の多い画面なら数十〜百 KB 程度になる。

レイアウトの調整には `bun tools/image-scores.ts [fixture...]` が使える。各ページのスコアを出し、`*.actual.png` を残す。

## スクリプトと DOM

スクリプトから見える Web API(Node、Element、イベント、URL など)は、**JavaScript で書いたプレリュード**(`crates/kasumi-engine/src/js/prelude.js`)が実装している。プレリュードはエンジンを 1 つのホスト関数だけで呼ぶ。引数は操作名とプリミティブ値で、ノードは数値の id として行き来する(`js/mod.rs` の `call`)。

```
ページのスクリプト ──▶ prelude.js (API の形、イベントの伝播、ラッパーの同一性)
                          │ host("setAttribute", 12, "class", "x")
                          ▼
                     js/mod.rs (DOM の木の読み書き、セレクタ照合、HTML のパースと直列化)
```

- FFI が 1 関数で済むので、`unsafe` は `kasumi-js` の中の小さな範囲に収まる。インターフェースごとに JSC のクラスを定義しない。
- API の形(プロパティ、既定値、例外の種類)は JS 側、木の整合性(循環の禁止など)は Rust 側が守る。
- ラッパーは id ごとに 1 つを `Map` で保持する。ドキュメントが生きている間は解放されない(レルムはナビゲーションごとに作り直す)。
- 呼び出しごとに文字列の受け渡しがあるので速くはない。60fps を狙わない前提での選択。遅さが問題になったら、よく使う操作から専用の経路に置き換える。
- エンジンからスクリプトへの通知(`DOMContentLoaded`、`load`、`readyState`)は、プレリュードが公開する `__kasumi` を評価して行う。

パーサは `</script>` ごとに止まり、その時点までの木に対してスクリプトを実行する(`runtime.rs` の `load_document`)。外部スクリプトと `defer` に対応。`async` は `defer` と同じ扱い、`type="module"` は未対応。タイマーは実時間で動く。`script.evaluate` の `awaitPromise` はまだ無い。

## テストの種類

| 場所 | 何を確かめるか |
| --- | --- |
| `tests/bidi/` | BiDi コマンド・イベント単体の振る舞い |
| `tests/golden/` | 各フィクスチャを開いた直後の a11y ツリーと画像が Chromium と一致するか |
| `tests/scenarios/` | エージェントの一連の操作(開く → 探す → クリック → 遷移先を見る)が通るか |
| `tests/support/*.test.ts` | 比較ロジック自体 |

## ページを開いてから a11y ツリーが出るまで

1. `net::http` が本文を取得する。
2. `html` がトークン列にし、ツリー構築で `dom::Document` を作る。HTML Standard §13.2 のサブセットで、未対応の範囲は `html/mod.rs` の冒頭に列挙してある。
3. `a11y::build` が DOM から `AxNode` の木を作る。ロールは Chromium の内部ロール名。

スタイルとレイアウトがまだ無いので、a11y は次の 2 つを要素名の表で代用している(`a11y.rs` の `NOT_RENDERED` と `BREAKS_TEXT`)。CSS が入ったら算出値に置き換える。

- 描画されない要素(UA スタイルシートの `display: none`)
- テキストの行の区切り(ブロックレベルの要素)。空白の畳み込みと行頭・行末の空白の除去に使う
