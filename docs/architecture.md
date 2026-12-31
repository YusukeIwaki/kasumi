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
├───────┬────────┤
│ -js   │ -tls   │ OS やライブラリの安全なラッパー。unsafe はここだけ
└───────┴────────┘
```

依存は上から下への一方向。

| クレート | 責務 | 持ち込まないもの |
| --- | --- | --- |
| `kasumi` | CLI、WebSocket サーバー | プロトコルの解釈、ブラウザの状態 |
| `kasumi-bidi` | `Session::handle_message(&str) -> Outcome` と `Session::handle_notice(Notice) -> Outcome`。コマンドの検証、エラーコード、購読管理 | ソケット、ブラウザの振る舞い |
| `kasumi-engine` | `Engine`(操作)と `Event`(通知)。ナビゲーション、DOM、スタイル、レイアウト、a11y、描画 | JSON、BiDi の用語、JSC の型 |
| `kasumi-js` | `Context::evaluate` とホスト関数の登録。JSC の C API を直接叩く | DOM や Web API の知識 |
| `kasumi-tls` | 接続(開く・読む・書く・閉じる)、TLS、エンジンスレッドが眠る場所(`Reactor`)。OS のシステムコールと OS の TLS 実装を直接叩く | HTTP の知識 |

## プロトコルを差し替えられる理由

操作の入口は `kasumi_engine::Engine` のメソッド、出口は `kasumi_engine::Event` だけ。BiDi はその上の1つのアダプタにすぎない。将来、より効率的なプロトコルや、プロトコルなしのインプロセス API(JNI / C ABI)を足すときは、`kasumi-bidi` と同じ階層にクレートを足す。エンジンは変えない。

テストは BiDi 経由で書くので、BiDi はなくならない前提でよい。ただし「BiDi のテストでしか保証されない振る舞い」をエンジンではなく BiDi 層に書いてしまうと、他のアダプタで失われる。振る舞いはエンジンに置く。

## 並列と I/O

目標は、1 つの BiDi セッションで 300 の BrowsingContext を並列に動かすこと。そのために決めてあること(#4):

- **エンジンスレッドは複数にできる形にする。** コンテキストはどれか 1 本のエンジンスレッドに属し、そのスレッドがイベントループ、DOM、スクリプトを持つ。スレッドをまたぐ共有状態は持たない。今は 1 本だけで、`Engine` はそのスレッドへのチャネルを包んだハンドル(`Clone + Send`)。
- **スレッド内では JavaScriptCore の VM を共有する。** コンテキストごとに VM を作ると 1 つあたり約 1.7 MB かかる。同じスレッドのコンテキストが 1 つの VM(ヒープ、コンパイル済みコード、GC)を共有し、グローバルオブジェクトだけを別にすると、約 0.4 MB になる。コンテキスト同士は互いのオブジェクトを見られない。
  - 内訳(#72 と #76 で計測、2026-12-31): 空のコンテキストは約 360 KB。JavaScriptCore の空のグローバルオブジェクトが約 130 KB、残りがプレリュード(`js/prelude.js`)を評価して出来るもの。
  - メモリを使うのは定義より**実行**。関数を 1 つ定義するのは 150 バイトほどだが、レルムで初めて実行する関数(JavaScriptCore が JS で書いている組み込み関数を含む)は、そのレルム用のコードブロックを持つ。`location` の `URL` を 1 つ作るだけで約 40 KB かかっていた(正規表現、分割代入、`replace` などを初めて動かすため)。プレリュードの起動時に動かすコードは少なく保つ。
  - **多くの文書が使わない部分は、最初に使われたときに作る**(#76)。呼ばれない関数の中で定義したものは、呼ばれるまで存在しない。対象と、作ったときに増える量(初回の実行にかかる分を含む):

    | 部分 | 作られるとき | 増える量 |
    | --- | --- | --- |
    | `location` | スクリプトが読んだとき、URL を反映する属性(`a.href` など)を読んだとき | 約 43 KB |
    | ユーザーの操作(フォーカス、クリックの既定動作、ポインタとキーボード、テキストの編集、Tab の移動) | 最初の入力、`click()`、`focus()` / `blur()`、テキストの選択範囲の API | 約 28 KB |
    | フォームのコントロールのインターフェース(5 つ) | その要素のラッパーを最初に作ったとき、スクリプトが名前を読んだとき | 約 56 KB |
    | 表のインターフェース(4 つ) | 同上 | 約 38 KB |
    | プロパティを持つ要素のインターフェース(`a`、`img` など 7 つ) | 同上 | 約 36 KB |
    | プロパティを持たない要素のインターフェース(`div` など 14 個) | 同上 | 約 32 KB(最初の 1 つが約 16 KB) |

    グローバルの名前(`HTMLAnchorElement` など)は、読まれたときにインターフェースを作って自分を普通のプロパティに置き換えるアクセサ。読む前に `Object.getOwnPropertyDescriptor(window, "HTMLAnchorElement")` を見るとアクセサに見える点だけが Chromium と違う。名前 31 個で約 7 KB。
  - 試して採らなかったもの: イベントのサブクラス 5 つの遅延(約 5 KB)、`onclick` などのハンドラ属性 11 個(約 8 KB)、`Element` と `HTMLElement` の反映属性 10 個(約 3 KB)。どれも多くのページが使い、減る量が小さい。
  - **全コンテキストが評価するスクリプト(プレリュード、BiDi のヘルパー)は、スレッドごとに 1 回だけパースして共有する**(`kasumi-js` の `evaluate_shared`、JavaScriptCore の `JSScript`)。`JSEvaluateScript` は評価のたびにソースの文字列を複製し、コンテキストがそれを持ち続ける(1 文字 2 バイト。60 KB のプレリュードで、コンテキストごとに約 120 KB)。プレリュードを大きくしても、この分は増えなくなった。
- **解放したレルムは、まとめて回収する。** JSC のタイマー駆動の GC はランループが無いと動かないので、解放したコンテキストの数が生きている数の 1/4 を超えたら同期的に回収する(`kasumi-js` の `Drop`)。毎回回収すると、300 コンテキストではナビゲーションごとに 60 ms かかる。
- **ネットワークはノンブロッキング I/O(Linux と Android は epoll。macOS / iOS は Network.framework。「TLS」の節を参照)。** WebSocket のように開いたままの接続が多数あっても、スレッドを占有しないため。接続は keep-alive で使い回し、1 ホスト(とポート)あたりの同時接続は Chromium と同じ 6 本。超えた分は順番を待つ。この上限はコンテキストごとではなくエンジンスレッド全体で数える。名前解決だけはブロッキングの API しか無いので、別スレッドで行う。
- **使い終わった接続は 5 分で閉じる。** 応答を受け取り終えた接続は、同じ相手への次の要求のために開けておき、5 分のあいだ使われなければ閉じる(`KASUMI_IDLE_CONNECTION_MS` で変えられる)。5 分は Chromium の実測: 290 秒後の要求は同じ接続に載り、310 秒後の要求は新しい接続になった。Chromium は次の要求のときにまとめて片付けるが、kasumi は時間が来たら自分で閉じる(多数のコンテキストが開いたままになる使い方で、接続を持ち続けないため)。
- **エンジンスレッドはイベントループになっている。** 要求、通信の進展、いちばん早いタイマーの期限のどれかを `kasumi-tls` の `Reactor::wait` で待つ。エンジンスレッドは通信を待って止まることがない。応答が届いたら、それを待っていた処理(下の「読み込みの進み方」)の続きを進める。
- **`Engine` のメソッドのうち、通信を待つものは結果をコールバックで返す。** 今は `navigate` だけ。それ以外は呼び出したスレッドが返事を待つ(エンジンスレッドはすぐ返すので、待ち時間は短い)。イベントも購読者のコールバックで届く。どちらのコールバックもエンジンスレッドで呼ばれるので、中でブロックしてはいけない。
- **注目されていない文書のタイマーは間引く**(#69)。「エージェントは一度にいくつもの文書には集中しない」ことを使う。ブラウザがバックグラウンドのタブにしていることと同じで、数字は Chromium の実測に合わせてある(裏のタブでは、`setInterval(…, 10)` も `setTimeout(0)` の連鎖も 1 秒に 1 回、`requestAnimationFrame` は 0 回、間引きは裏に回った瞬間から始まる)。
  - **注目**: その文書を対象にした要求が来てから 10 秒間(`KASUMI_ATTENTION_MS` で変えられる)。読み込み中と、`load` から 10 秒間も注目中として扱う(読み込み直後の初期化を遅らせないため)。同じページの中(親と iframe)では、最後に要求の対象になった文書だけが注目中になる。
  - **注目していない文書**: タイマーは、期限の次の「全文書共通の 1 秒の刻み」まで待たされる(`runtime.rs` の `timer_due`)。刻みを揃えるので、文書がいくつあってもエンジンスレッドが起きるのは 1 秒に 1 回で済む。`requestAnimationFrame` のコールバックは保留のまま、注目が戻ると再開する。
  - **間引かないもの**: 通信の応答とイベント。止めるのではなく間引くので、セッションの維持などは遅れるだけで止まらない。
  - ページには伝えない: `document.visibilityState` は `visible` のまま。ページの振る舞い(と a11y ツリー)を変えないため。
  - 効果(`bun tools/idle-contexts.ts`、300 コンテキストがそれぞれ 10 ms ごとにポーリング、release、Linux aarch64、2026-12-31): 注目中はプロセスの CPU が約 100%(エンジンスレッド 1 本を使い切る)、注目が外れると約 1%。
- **時間は実時間で進める。** タイマーを先送りする仮想時計は使わない。ポーリングするページが、待ち時間なしでサーバーを叩き続けることになるため。
- **`wait: "complete"` は仕様どおり `load` で返す。** Chrome と Firefox の BiDi も同じ。「通信が落ち着くまで待つ」(Puppeteer の `networkidle0` など)は BiDi の機能ではなく、クライアントが `network.*` イベントで未完了のリクエストを数えて実現している。kasumi は独自の待機コマンドを作らず、`network.beforeRequestSent` / `responseCompleted` / `fetchError` を仕様どおりに送ることで、既存のクライアントの待ち方がそのまま働くようにする。**`network.*` のイベントはまだ送っていない**(#53)ので、今はこの待ち方は使えない。

### 読み込みの進み方

ナビゲーションは `runtime.rs` の `Navigation` が段階を持ち、応答が届くたびに `advance` で進めるところまで進む。

1. **文書を要求した。** 応答が届くまで、コンテキストは前の文書を見せ続ける。届いたら新しい文書と新しいレルムに切り替える。
2. **パース中。** `<script src>` に当たると取得を始め、届くまでパーサだけが止まる(`defer` / `async` は止めずに取得だけ始める)。止まっている間も、そこまでの木はページにあり、タイマーや `script.evaluate` から見える。
3. **パース完了。** `defer` のスクリプトが全部届いたら文書順に実行し、`DOMContentLoaded`。
4. **`DOMContentLoaded` 済み。** スタイルシート(`<link>` と `@import`)が全部届いたら `load`。

- スタイルシートは、パーサが止まるたび・終わったときと、スタイルを使う要求(a11y ツリー、スクリーンショット)が来たときに、文書から探して未取得のものを要求する。届いていないものがある間、a11y ツリーとスクリーンショットの要求は届くまで保留する(エンジンスレッドは止めない)。
- **スクリプトが挿入した `link` 要素**は、スクリプトの実行が終わったところで見に行く(`Page::inserted_sheets` → `Runtime::start_sheets`)。スタイルシートを指していれば要求し、届いたらその要素に `load`、取得できなければ `error` を送る(`Page::awaited_sheets`)。ページがすでに持っているシートなら、要求せずにイベントだけを(挿入とは別の機会に)送る。バンドラのランタイムは、CSS のチャンクをこの `load` で待ってからページを切り替える(Turbopack)。対象は、スクリプトが直接挿入した `link` だけ: パーサが置いた `link` と、挿入された部分木の奥にある `link` は、シートは読むがイベントは送らない(#105)。
- 進行中のナビゲーションがあるコンテキストで新しいナビゲーションを始めると、前のものは中止になる(`navigationAborted`、待っていた `navigate` は `unknown error`)。コンテキストを閉じたときも、待っていた `navigate` はエラーで終わる。
- 取得が 30 秒進まなければ失敗にする。
- 応答を届いた分ずつ受け取る口(`fetch` のストリーミング、Server-Sent Events 用)はまだ無い。HTTP の状態機械は届いた分ずつ進むが、エンジンには完了した応答だけを渡している。

### BiDi クライアントへの送信

`kasumi`(bin)は接続ごとに、読むスレッドと、セッションを動かして書くスレッドを持つ。セッションのスレッドは、クライアントからのメッセージとエンジンからの通知(`Notice`: イベント、後から返るコマンドの結果)が届いた順に並ぶ 1 本のキューを処理する。そのため、イベントはコマンドの応答を待たずに送られ、`navigate` が終わっていなくても次のコマンドを受け付ける。

ナビゲーションのイベントは、それを待っていた `navigate` の応答より先に送る。

### 計測

`bun tools/many-contexts.ts`(Linux aarch64、release ビルド、ローカルのサーバー、2026-12-30):

| | メモリ (RSS) | 1 コンテキストあたり |
| --- | --- | --- |
| 起動直後 | 10 MB | |
| 空のコンテキスト 300 個 | 166 MB(#72 のあとは 161 MB、#76 のあとは 117 MB) | 1.1 ms |
| 順にナビゲーション(3 巡) | 255〜290 MB(#76 のあとは 199〜212 MB) | 2.5 ms |
| 300 個を同時にナビゲーション | 274 MB(#76 のあとは 219 MB) | 2.5 ms |
| a11y ツリーを順に取得 | 269 MB | 1.7 ms |

2026-12-31 に Linux x86_64 で測り直した値(CSS・レイアウト・DOM API・fetch・履歴・cookie を足したあと): 起動直後 13 MB、空の 300 個 142 MB(1.0 ms)、順にナビゲーション 254〜279 MB(2.8 ms)、同時にナビゲーション 283 MB、a11y ツリーを順に取得 311 MB(1.2 ms)。機械が違うので上の表とそのままは比べられないが、空のコンテキストあたり約 0.39 MB から約 0.43 MB に増えている。

ブロッキングだったときは順のナビゲーションが 2.3 ms だった。スレッドをまたぐ往復が増えた分だけ遅い。ローカルのサーバーは即答するので、同時に開いても 1 スレッドでの処理時間がそのまま出る。差が出るのは応答が遅いサーバーで、待ち時間が重なる。バイナリは 857 KB から 922 KB になった。

## 現在の実装範囲

何に対応していて何がまだか(BiDi のコマンドとイベントを含む)は [features.md](features.md) にまとめてある。この文書は仕組みと、Chromium や仕様との細かい違いを書く。

BiDi のコマンドごとの細部:

- `session.new`: capability は `acceptInsecureCerts` だけを解釈する。
- `browsingContext.captureScreenshot`: `origin` は `viewport` / `document`、`clip` は `box` / `element`。`format` は受け取るだけで常に PNG。撮る範囲が空なら `unable to capture screen`。
- `input.performActions` / `input.releaseActions`: マウス、ホイール、キーボード。下の「マウスの入力」「キーボードの入力」。
- `browsingContext.locateNodes`: `css`、`accessibility`、`innerText`。`xpath` と `context` は `unsupported operation`。
- `browsingContext.navigate`: `http:`、`https:`(Linux と macOS / iOS)、`about:blank`。URL は WHATWG URL のパーサで読む。Chromium と同じく現在の文書を基準にはせず、相対 URL は `invalid argument`。IDNA、IPv6、`file:`、認証情報つきの URL は未対応で `unknown error`。期待値は `bun tools/url-capture.ts` で Chromium から採取する。リダイレクトは追う(下の「リダイレクト」)。gzip と deflate の応答は展開する。本文は UTF-8 の HTML として解釈する(「外部クレート」の文字コードの項)。`wait` は仕様どおりで、省略時は `none`。
- `script.evaluate` / `script.callFunction` / `script.disown` / `script.getRealms`: 値の直列化は下の「スクリプトの値の受け渡し」。`awaitPromise: true` なら、スクリプトが作った Promise(Chromium と同じく `then` を持つもの全般)が決着するまで応答を待つ。待っているあいだも他のコマンドは処理される。文書がナビゲーションで入れ替わると `unknown error`、コンテキストが閉じられると `no such frame` で終わる。サンドボックスは未対応。
- `browsingContext.getTree`: iframe の子コンテキストを入れ子で返す(下の「iframe」)。`root` があればそのコンテキスト(iframe でもよい)を根にした木だけを返し、根には親の id が付く。無い id は `no such frame`。`maxDepth` より深い子は `children: null` になる。
- `storage.getCookies` / `storage.setCookie` / `storage.deleteCookies`: 下の「cookie」。
- `browsingContext.reload`: `ignoreCache` は受け取るだけ(キャッシュが無いので常に取り直す)。`browsingContext.traverseHistory` は下の「履歴」。

## form の送信

`submit` イベントがキャンセルされなければ、エンジンがフォームを送ってナビゲーションする(`js/form.rs`)。何を送るか(コントロールの選別、`select` や `textarea` の値、改行の CRLF 化)と、3 つの符号化(urlencoded / multipart / text/plain)、ボタンの `formaction` / `formmethod` / `formenctype` による上書きを行う。要求には、送信元の文書の `Origin`(POST のとき)と `Referer` が付く。リンクをたどるときも `Referer` が付く。POST のあとのリダイレクトは、307 / 308 だけがフォームを送り直し、それ以外は GET になる。

正しさは Chromium との一致で確かめる: `fixtures/nav-form` のフォームを両方で送信し、サーバーに届いた要求と行き着いた URL を比べる(`tests/bidi/form.cases.ts`、記録は `bun tools/form-capture.ts`)。

- 仕様と違って Chromium に合わせた点: ボタンの `formenctype` は `Content-Type` を決めるが、本文が text/plain の形になるのは form 自身の `enctype` も text/plain のときだけで、それ以外は urlencoded になる(multipart は別で、ボタンの指定どおり)。
- 未対応: 送信前の入力の検証(`required` など)、`target`(常に同じコンテキストで開く)、ファイル、画像ボタンのクリック位置(0 を送る)、Enter キーなどによる暗黙の送信の一部。

## 履歴

コンテキストごとのセッション履歴は `runtime.rs` の `History` が持つ: エントリーの列(URL、`pushState` の状態、どの文書のものか)と現在位置。最初のエントリーは、コンテキストを作ったときの `about:blank`。文書は覚えておかない(bfcache は無い)。**戻る・進む・再読み込みは、そのエントリーの URL を GET で取り直す**(#27 の決定。軽さを優先)。

- 文書を替える遷移(BiDi の `navigate`、リンク、form、`location` への代入)は、文書が届いたとき(`commit`)にエントリーを足す。`location.replace`、今と同じ URL への遷移、文書の `load` より前にスクリプトが始めた遷移は、足さずに今のエントリーを置き換える(Chromium と同じ)。
- スクリプトから見える `URL` クラスは、パースと直列化をエンジンの URL パーサ(`net/url.rs`、ホスト操作 `url`)に任せる。JS 側が持つのは直列化した文字列だけで、各部分は読まれたときにそこから切り出し、設定されたときは組み立て直してもう一度パーサに通す(通らなければ何も変えない)。`searchParams` は初めて読まれたときに作り、URL と互いに更新し合う。期待値は `tests/bidi/url.cases.ts` の `SCRIPT` を Chromium で採ったもの(`bun tools/url-capture.ts`)。Chromium に合わせて標準と違えてある点: `search = "?"` は `?` を残さない、special でないスキームから special なスキームへは変えられる。パーサが受けないもの(IPv6、非 ASCII のホスト、`file:`)は `new URL` でも `TypeError` になる。
- 文書を替えない変化は、スクリプトから見てその場で起きる: フラグメントだけの遷移と `history.pushState` / `replaceState` は、ホスト操作の中でページの URL と履歴の見え方(`js/history.rs` の `HistoryView`)を書き換え、何をしたか(`Move`)を残す。イベントループがそれを拾って `History` に反映し、イベントを出す(`follow_links`)。
- `history.back()` / `forward()` / `go()` と `browsingContext.traverseHistory` は、行き先が同じ文書のエントリーなら文書をそのままにして `popstate`(フラグメントだけが違えば続けて `hashchange`)を起こし、別の文書なら取り直す。取り直した文書には、そのエントリーの状態が `history.state` として戻る。
- BiDi のイベント: 文書を替える遷移は `navigationStarted` → `navigationCommitted` → `domContentLoaded` → `load`。フラグメントだけの遷移と、同じ文書の中の戻る・進むは `fragmentNavigated`。`pushState` / `replaceState` は `historyUpdated`。

正しさは Chromium との一致で確かめる: `fixtures/nav-history` で `tests/bidi/history.cases.ts` の手順を両方で踏み、手順ごとに URL、`history.length`、`history.state`、文書に届いたイベント、BiDi のイベントを比べる(記録は `bun tools/history-capture.ts`。Chromium の側は、比べられるように bfcache を切って採る)。

- 仕様と違って Chromium に合わせた点: フラグメントだけの遷移でも `popstate` が(`hashchange` より先に)起きる。`pushState` の URL が空文字列なら URL を変えない。`hashchange` は、フラグメント以外が同じ URL の間を動いたときだけ起きる。
- Chromium と違う点: POST で届いた文書に戻るときも GET で取り直す(Chromium は再送信を確かめる)。`load` より前の遷移は、利用者のクリックによるものでもエントリーを置き換える(Chromium はスクリプトが始めたものだけ)。`browsingContext.reload` の引数が不正なら、仕様どおり何もせず `invalid argument`(Chromium は再読み込みしてからエラーを返す)。
- `pushState` の状態は文書より長生きするので、文字列にして持つ(プレリュードの `serializeState`)。JSON で書けるものに加えて `undefined`、`NaN` など、`Date`、`Map`、`Set`、`BigInt` は元どおりに戻る。循環は `DataCloneError`、それ以外のクラスのオブジェクトはただのオブジェクトになる。
- 未対応: `pageshow` / `pagehide` / `beforeunload` / `unload`、Navigation API(`window.navigation`)、`history.scrollRestoration` の効果(履歴を移動してもスクロール位置は戻さず、覚えるだけ)、iframe の中の遷移を親の履歴に入れること(iframe は自分の履歴を持つ)。

## cookie

cookie は `net/cookie.rs` の `Jar` が持つ。エンジンに 1 つで、すべてのコンテキストが共有する(ユーザーコンテキストは 1 つ)。エンジンが動いている間だけのもので、保存はしない。

- **要求を出すのは 1 か所**(`runtime.rs` の `dispatch`)。だれのための要求か(`Asker`: 頼んだ文書、トップレベルの文書のサイト、種類、cookie を伴うか)から、付ける `Cookie` と `Sec-Fetch-Site` / `-Mode` / `-Dest` / `-User` を決める。リダイレクトの先への要求も同じ場所を通り、応答(リダイレクトの応答も)の `Set-Cookie` は `receive` の入り口で取り込む。
- 受け取るときの検査(`Domain` が要求のホストに合うか、Public Suffix でないか、`Secure` は安全な接続からか、`__Secure-` / `__Host-` の条件、`SameSite=None` は `Secure` が必須、大きさの上限、有効期限は長くても 400 日)と、送るときの選別(ホスト、パス、`Secure`、`HttpOnly`、`SameSite`)は RFC 6265bis と Chromium の実測による。
- `SameSite`: 属性の無い cookie は `Lax` として扱う。別サイトからのトップレベルの遷移には `Lax` まで(GET のとき)、別サイトのページが読み込むものや `fetch` には `None` だけが付く。BiDi の `navigate` など利用者が始めた遷移は同一サイト扱い。Chromium の「Lax + POST」(属性の無い cookie は、作られて 2 分以内なら別サイトからの POST にも付く)も同じにしてある。
- `document.cookie` は、ページが `Jar` を共有して直接読み書きする(ホスト操作 `cookie` / `setCookie`)。`HttpOnly` の cookie は見えず、置き換えられない。
- BiDi の `storage` モジュール: cookie は分割しない(partitioned cookie は未対応)。`partition` に `sourceOrigin` があれば、Chromium と同じく「そこには何も無い」として扱い、`setCookie` は `unsupported operation`。Chromium に合わせた点: 属性の無い cookie の `sameSite` は `"none"` と報告する。ドメイン全体の cookie は `domain` を先頭の `.` つきで表し、フィルターもその表記で比べる。
- 仕様のとおりにして Chromium と違う点: 引数の型が違えば `invalid argument`、知らない `userContext` は `no such user context`(Chromium は空の結果や別のエラーを返す)。`SameSite=None` で `Secure` でない cookie の `setCookie` は `unable to set cookie`(Chromium は成功を返して何も保存しない)。
- 未対応: partitioned cookie(`Partitioned`)、cookie の個数の上限、サードパーティ cookie の制限(Chromium 159 の既定と同じく制限しない)、base64 で渡された値、iframe の中の文書の細かい扱い(トップレベルとサイトが同じかどうかだけを見る)。

### Web Storage

`localStorage` と `sessionStorage` は `js/storage.rs` の `WebStorage` が持つ。cookie の `Jar` と同じく、エンジンに 1 つをすべての文書が共有し、エンジンが動いている間だけのもの(保存はしない)。

- 領域の鍵は、`localStorage` がオリジン、`sessionStorage` が「トップレベルのコンテキスト + オリジン」。コンテキストを閉じると、その `sessionStorage` を捨てる。
- `http:` / `https:` 以外の文書(`about:blank` など)は領域を持たず、`localStorage` を読むと `SecurityError`。
- 1 つの領域は、キーと値を合わせて UTF-16 で 5M 単位まで。超える `setItem` は `QuotaExceededError`。
- `Storage` の形(名前付きプロパティを含む)はプレリュードが `Proxy` で作る。最初に `localStorage` / `sessionStorage` / `Storage` を読んだ文書だけが払う。キーの並びは入れた順(Chromium はハッシュ順で、仕様は順序を決めていない)。
- 変更は `WebStorage::changes` に溜まり、イベントループ(`runtime.rs` の `broadcast_storage`)が、同じ領域を見ているほかの文書の `window` に `storage` イベントを届ける。変えた文書自身には届かない。
- BiDi から中身を読む手段は無い(仕様に無い)。`script.evaluate` で読む。

### サイトの判定と Public Suffix List

`app.example.co.uk` と `api.example.co.uk` が同じサイトかどうか、`Domain=co.uk` を拒否すべきかどうかは、Public Suffix List で決まる(`net/site.rs`)。#83 の決定で、リストを変換した表を自作のデータとしてバイナリに持つ。

- 表は `crates/kasumi-engine/src/net/public_suffix_list.deflate`。リストの規則(ICANN とプライベートの両方。Chromium と同じ)を ASCII にして並べ、DEFLATE で圧縮したもの(約 48 KB)。初めて使うときに自作の inflate で展開し(約 150 KB)、行の二分探索で引く。
- 作り直すのは `bun tools/psl-update.ts`(テストではないので外部に取りに行く)。手で編集しない。
- 表は Mozilla Public License 2.0(`public_suffix_list.md`)。
- `Sec-Fetch-*` は、Chromium と同じく信頼できる宛先(https と、このマシン)にだけ送る。`Sec-Fetch-Site` はリダイレクトの経路全体で最も遠い関係を言う。`Sec-Fetch-User` はマウスやキーボードの操作が始めた遷移と、BiDi のコマンドによる遷移に付く。

正しさは Chromium との一致で確かめる: `fixtures/cookie-session` のサーバーを TLS ありとなしで立て、`tests/bidi/cookie.cases.ts` の手順を両方で踏んで、サーバーに届いた要求(`Cookie` と `Sec-Fetch-*`)、`document.cookie`、最後に残った cookie を比べる(記録は `bun tools/cookie-capture.ts`)。`*.example.test` や `*.co.uk` の名前は、kasumi では `KASUMI_RESOLVE`、Chromium では `--host-resolver-rules` でこのマシンに向ける。

- **`KASUMI_RESOLVE`**(テスト用): `"*.test=127.0.0.1,name=address"` の形で、名前を別の名前やアドレスに接続させる。名前解決のないテスト環境のためのもので、TLS の証明書の照合も接続先の名前で行われる。

## リダイレクト

HTTP のリダイレクト(301 / 302 / 303 / 307 / 308 で `Location` があるもの)は、応答を受け取る 1 か所(`runtime.rs` の `redirected`)で追う。文書、スクリプト、スタイルシートは 20 回まで追い、それを超えるか、行き先が http(s) でなければ失敗にする。`Location` にフラグメントが無ければ、もとの URL のフラグメントを引き継ぐ。ナビゲーションの結果の URL と、以後の `load` などのイベントの URL は行き着いた先になる(`navigationStarted` だけは頼まれた URL)。`fetch` のリダイレクトは、CORS の規則があるので `net/fetch.rs` の `follow` が決める。

## fetch と CORS

スクリプトの `fetch` は 2 つに分かれている。

- スクリプトから見える部分(`Headers` / `Request` / `Response` / `AbortController`)は `prelude.js`。初めて使われたときに作る。
- **送ってよいか、応答をどこまで読ませてよいかの判定は `net/fetch.rs`(Rust)。** 同一オリジンポリシーと CORS が縛る相手はページ自身なので、ページのスクリプトが触れる側には置かない。`prelude.js` 側の検査は、Chromium と同じ例外を投げるためのもの。

流れ: スクリプトが `fetch` を呼ぶと要求がページに積まれ、イベントループ(`runtime.rs` の `start_requests`)が拾う。別オリジンで、単純でないメソッドやヘッダーを含むときは、先に `OPTIONS`(preflight)を送り、許可されたら本番の要求を送る。許可は `Access-Control-Max-Age`(既定 5 秒、上限 2 時間)のあいだ覚える。応答が届くと `__kasumi.fetched` でスクリプトに渡す。失敗の理由はスクリプトには伝えず(`TypeError: Failed to fetch`)、標準エラーに `kasumi: warning: …` として出す。

正しさは Chromium との一致で確かめる: `tests/bidi/fetch.cases.ts` のスクリプトを両方で走らせ、スクリプトが見た結果と、サーバーに届いた要求(メソッド、`Origin`、`Referer`、`Access-Control-Request-*` など)を比べる。Chromium 側の記録は `bun tools/fetch-capture.ts` が `fetch.chromium.json` に書く。

- 仕様と違って Chromium に合わせた点: `Access-Control-Allow-Headers: *` は `Authorization` も許す。
- リダイレクトは追う(301 / 302 / 303 / 307 / 308、20 回まで)。メソッドの書き換え、別オリジンをまたいだときの `Origin: null`、`Authorization` の除去、`redirect: "error"` / `"manual"` は Chromium と一致を確認済み。
- cookie と `Sec-Fetch-*` ヘッダーは、`fetch` に限らずすべての要求にイベントループが付ける(下の「cookie」)。`credentials` は cookie を送るか・受け取るかを決める。
- 本文はバイト列として扱う。スクリプトとエンジンの間は「バイナリ文字列」(1 文字が 1 バイト)で受け渡し、プレリュードの中でも本文はその形で持つ(ホスト操作の引数と戻り値はプリミティブだけ、という決まりのまま)。UTF-8 との変換はホスト操作 `utf8Encode` / `utf8Decode`。
- `arrayBuffer()` / `bytes()` / `blob()` / `formData()`、本文としての `ArrayBuffer`・型付き配列・`Blob`・`FormData`、`TextEncoder` / `TextDecoder`、`Blob` / `File`、`FormData`(form 要素からも作れる。ファイルは含まれない)がある。どれも最初に使われたときに作る(`makeFetch`)。
- `TextDecoder` が受け付けるのは UTF-8 だけ(#42 の決定のとおり。Chromium は Shift_JIS なども受け付ける)。
- **応答は届いた分ずつスクリプトに渡る。** HTTP クライアントの `stream`(`net/http.rs`)で出した要求は、ヘッダーがそろった時点で頭(`Part::Head`)が、以後は届いた分の本文(`Part::Body`。圧縮は解いてある)が `take_parts` で取れる。スクリプトの要求はすべてこれで出し、頭が届いたところで CORS の判定とリダイレクトの追従をして `fetch` の Promise を解決する(`runtime.rs` の `part`)。本文は `__kasumi.fetchedBody` / `fetchedEnd` で後から届き、プレリュードの `Source` にたまる。`text()` などは全部届くのを待ち、`Response.body`(`ReadableStream`)は届いた分から読める。頭が届いたあとの応答には時間切れが無い(SSE のように開いたままの応答のため)。
- `ReadableStream` は読む側だけ: 既定のリーダー、`tee()`、`for await`。`Blob.stream()`、`new Response(stream)` もある。
- `XMLHttpRequest` は `fetch` の上に作ってある(同じ要求、同じ CORS)。イベントの順序、`responseType`(`text` / `json` / `arraybuffer` / `blob`)、`timeout`、`abort()`、`upload`、届いた分だけの `responseText` は Chromium と比べてある。
- Chromium と違う点: 同期の `XMLHttpRequest`(`open` の第 3 引数が `false`)は `NotSupportedError`(エンジンスレッドは待たない)。本文がストリームの要求は、全部書かれるのを待ってから送る(Chromium は HTTP/2 でなければ失敗させる)。`upload` のイベントは送り始めた時点でまとめて起こす。`upload` にリスナーがあっても preflight を強制しない。
- 未対応: 書く側と変換のストリーム(`WritableStream` / `TransformStream` / `pipeTo` / `pipeThrough` / `TextDecoderStream`)、BYOB リーダー、`EventSource`(#96)、`responseXML` と `responseType = "document"`。

## スクリプトの値の受け渡し

オブジェクトやノードはレルムの外に出せないので、BiDi の RemoteValue への直列化と LocalValue からの復元は、**レルムの中で動く JavaScript**(`kasumi-bidi/src/modules/script.js`)が行う。

- エンジンが用意するのは、プロトコルを知らない口 1 つだけ: `Engine::call_helper(context, helper, argument, script)`。`helper` は関数を返すスクリプトで、レルムごとに 1 回だけ評価され、ページのスクリプトからは見えない。`script` を渡すと、それをクラシックスクリプトとして評価し、完了値(または投げられた値)を関数に渡す。関数の戻り値(文字列)がそのまま返る。
- BiDi 層はコマンドを JSON にしてこの関数に渡し、返ってきた JSON を応答にする。別のプロトコルを足すときは、自分の関数を持ち込めばよい。
- クライアントが持つハンドル(`resultOwnership: "root"`)の表は、この関数のクロージャにある。レルムと一緒に消える。
- ノードの `sharedId` は「レルムの番号.ノードの id」。プレリュードの `__kasumi.nodeId` / `__kasumi.node` で id とノードを行き来する。ナビゲーションの前の `sharedId` は `no such node` になる。
- レルムの番号は `ContextInfo::realm`。文書が替わるたびに新しくなり、BiDi では `realm-<番号>` として見える。
- `maxObjectDepth` の既定は null(無制限)、`maxDomDepth` の既定は 0。同じオブジェクトが 2 回出てきたら、2 回目は `internalId` で 1 回目を指す。
- `browsingContext.locateNodes` も同じ関数の中で探す。`css` は `querySelectorAll`、`innerText` は仕様の手順どおり(文字を含むいちばん深い要素)。`accessibility` だけはエンジンに聞く(`__kasumi.accessible`): a11y ツリーを作り、ロールと名前が一致するノードの元の要素を返す。ロールと名前は `kasumi:accessibility.getTree` に出るものと比べる。エージェントがツリーで見たロールと名前を、そのまま指定できる(#24)。ツリーに出ない要素は見つからず、ロールは `image` のように Chromium の内部名になる(ARIA の `img` ではない)。Chromium の BiDi も同じ(実機で確認済み)。`innerText` の `matchType` の既定が `full` であることも Chromium に合わせてある。
- `innerText` はまだ `textContent` と同じ(描画されない文字も含む)なので、`innerText` ロケータもそれに従う。
- まだ Chromium と違うところ: `querySelectorAll` などの結果はただの配列なので、`nodelist` / `htmlcollection` ではなく `array` になる(#47)。Proxy は見分けられないので `object` になる。

後から答えるコマンド(`awaitPromise`)は `Engine::call_helper_later` を使う。ヘルパーはトークンを受け取り、すぐ答える代わりに `__kasumi.later(token, promise)` を呼んで `undefined` を返せる。Promise が決着すると、その値がヘルパーの答えとしてエンジンスレッドから届く(`runtime.rs` の `deliver_answers`)。エンジンは Promise の中身を知らない: 直列化はこれまでどおりヘルパーが realm の中で行う。

## iframe

iframe の中身は、**必要になるまで読み込まない**(#68 の決定)。親ページと iframe を同時に動かし続けることはしない。

- iframe は子の BrowsingContext になる。文書の `load` のときと、`browsingContext.getTree` が呼ばれたときに、文書の中の `iframe` 要素を探して子コンテキストを割り当てる(`runtime.rs` の `find_frames`)。この時点では id と「親のどの要素か」を覚えるだけ(`Frame`)で、レルムも通信も無い。
- **その子コンテキストを対象にした要求が初めて来たとき**に、`src`(または `srcdoc`)を読み込む(`wake`)。要求は読み込みが終わるまで保留され、`load`(または失敗)の後に答える。`browsingContext.navigate` だけは、元の中身を読み込まずにそのまま遷移する。
- 親の a11y ツリーには `Iframe` ノードだけが出る(名前は `title`)。中身は子コンテキストのツリー。Chromium の `Accessibility.getFullAXTree` も同じ分け方をする。
- 親の `load` は iframe を待たない。iframe 要素の `load` イベントは発火しない。スクリーンショットでは、iframe の部分は大きさだけ確保して空白(`fixtures/iframe-basics` の `outer` の画像が `failing` のままなのはこのため)。
- iframe 要素が文書から消えるか、親が別の文書に遷移すると、子コンテキストは破棄される(`contextDestroyed`)。スクリプトが後から足した iframe は、次に `getTree` が呼ばれたときに見つかる。
- 子コンテキストの URL は、読み込む前から「読み込んだらそうなる URL」を返す(`about:srcdoc` を含む)。`contextCreated` の時点では、Chromium と同じく `about:blank`。
- まだ無いもの: 親と子のスクリプトのやり取り(`contentWindow`、`postMessage`、子から見た `parent` / `top`)。親のスクリプトが iframe に触れたのをきっかけに読み込むこと(#68 の段階 3)。親の座標でのクリックが iframe の中の要素に届くこと(子コンテキストを対象に、子の文書の座標でクリックすることはできる)。子の文書は、iframe の大きさではなくビューポートの大きさでレイアウトされる。

計測(release、Linux aarch64、2026-12-31): iframe を 4 つ持つページを 300 コンテキストで開いた状態で 257 MB。子コンテキスト 1200 個を `getTree` で数えても 261 MB(1 つあたり数 KB)。1200 個すべてを読み込むと 900〜1300 MB(1 つあたり 0.6〜0.8 MB)になる。

## マウスの入力

`Engine::pointer` が、ポインタの移動・ボタンを押す・離すを順に行う。BiDi 層は `input.performActions` をこの 3 つに直すだけで、要素を基準にした移動(`origin` が要素)は `Engine::center` で座標にしてから渡す。

- **どの要素の上か**は、押すたび・離すたびにレイアウトし直して決める(前のイベントのハンドラがページを変えているかもしれないため)。レイアウトは、塗る矩形と一緒に「この要素はここにある」という見えない矩形(`layout::Rect::area`)を出す: 要素の箱ごとに 1 つ、インライン要素は単語ごとに 1 つ。ある点を含む最後の(いちばん手前に塗られる)ものが、そこにある要素。
- 要素の中心は、その要素(または子孫)の最初の矩形の中心。ブロックなら箱の中心、インラインなら最初の単語の中心になる。仕様は「最初の client rect の中心」なので、複数の単語にまたがるインライン要素では少し左に寄る。
- **文書はスクロールする**(#120。#61 の「持たない」を改めた)。ビューポート(1280x1024)は文書の上を動く窓で、`Page::scroll` がその左上の位置。動かすのは `scrollTo` / `scrollBy` / `scrollTop` / `scrollIntoView()` と、下の `scrollIntoView` アクション、ホイールだけで、位置は文書の大きさ(`layout::extent`。固定された箱を除いた矩形の右端・下端と、ビューポートの大きい方)に収める。動いたら、イベントループが次に回るとき `document` に `scroll` イベントを 1 回送る(何回動いても 1 回。泡のように `window` まで届く)。`position: fixed` の箱とその中身は矩形に `fixed` の印が付いていて、スクロールで動かない。箱ごとのスクロール(`overflow`、#67)、`behavior: "smooth"`、`position: sticky`は無い。
- **ホイール**(`wheel` ソースの `scroll` アクション、#121)は、ビューポートの点(または要素の中心からずらした点)にある要素に `wheel` イベント(`WheelEvent`、`deltaMode` はピクセル)を送り、キャンセルされなければ文書を `deltaX` / `deltaY` だけスクロールする(`PointerAction::Wheel`)。ポインタの位置は変わらない。`window`・`document`・ルート要素・`body` の `wheel` / `touchstart` / `touchmove` のリスナーは既定で passive(`preventDefault()` が効かない)で、`{ passive: false }` を付けたものと、ほかの要素のリスナーだけがスクロールを止められる。`origin: "pointer"` は仕様どおり `invalid argument`。ビューポートの外の点でも受け付けるのはクリックと同じ(仕様では `move target out of bounds`)。動きは 1 回で済ませ、`duration` の時間はかけない。
- ポインタの座標は**ビューポートからのもの**(`clientX` / `clientY`。`pageX` / `pageY` はスクロール位置を足したもの)。ただし**ビューポートの外もそのままクリックできる**: 座標がビューポートをはみ出していてもよく、要素を基準にした移動(`origin` が要素)はスクロールせずにその要素の今の位置を指す。`move target out of bounds` になるのは、文書の左上より手前の点と、レイアウトされていない要素(`display: none` など)だけ。
- `none` ソースの **`scrollIntoView` アクション**(#104)は、`Element.scrollIntoView()` と同じ計算(`Page::scroll_into_view`)でビューポートを動かす。`block`(既定 `start`)と `inline`(既定 `nearest`)は箱を置く位置で、`onlyIfNecessary: true` のときは、箱の全体がすでにビューポートに入っていれば何もせず、入っていなければ指定どおりに動かす。固定された箱は動かさない。「要素まで動かしてからクリックする」列を 1 回の `performActions` で送るクライアントのためのもの。存在しない `sharedId` は `no such node`、レイアウトされていない要素は `pointerMove` と同じ `move target out of bounds`(WebDriver の手順では `element not interactable` だが、BiDi にこのエラーコードが無いため)。chromium-bidi にまだ無いアクションなので、基準は仕様と、`Element.scrollIntoView()` の Chromium での結果(`fixtures/js-scroll`)。
- 重なりの手前・奥は、矩形の順序(塗る順)で決まる。`z-index` はまだ塗る順に反映されていない(#49)ので、ヒットテストにも反映されていない。`overflow` で切り抜かれて見えない部分もクリックできてしまう(#67)。
- イベントはプレリュードの `__kasumi.pointerDown` / `pointerUp` が発火する: `pointerdown` → `mousedown` →(フォーカスの移動)→ `pointerup` → `mouseup` → `click`。`click` は、押した要素と離した要素に共通するいちばん近い祖先に届く。順序と中身は Chromium で確かめたもの(`tests/bidi/input.test.ts`)。無効なフォーム部品には `pointerdown` / `pointerup` だけが届く。
- **既定の動作**は `dispatchEvent` の中にある(DOM の activation behavior)。ユーザーのクリックでも、スクリプトの `element.click()` でも同じに働く: チェックボックスとラジオボタンの切り替え(`input` と `change` の発火、`preventDefault` での巻き戻し)、`label` から部品へのクリックの転送、リンクのナビゲーション。フォームの送信はまだ無い(#27)。
- **リンク**は、ホスト操作 `navigate` がページに行き先を書き残し、イベントループが次の周回でナビゲーションを始める。同じ文書の中のフラグメントへの移動と、`target` が別のコンテキストを指すリンクは、まだ何もしない。
- **フォーカス**は `Page::focused` にあり、`focus()` / `blur()`、`document.activeElement`、a11y ツリーの `focused` がこれを見る。Chromium と同じく、要素にフォーカスがあるときも `RootWebArea` は `focused` のまま。
- ポインタが動いただけでは何も発火しない(`pointermove` / `mousemove` / `mouseover` などは未実装)。`pointerMove` の `duration` は待たずに飛ぶ。`pause` の `duration` はセッションのスレッドが待つ。

## HTML パーサ

`html/tree_builder.rs` は、仕様の挿入モードを 1 組の規則に畳んだ作りになっている。正しさは Chromium の DOM との一致で確かめる(`bun tools/dom-diff.ts <fixture>` が、直列化した文書の差分を出す)。

- 表の中に置かれた表以外の内容は、表の前に移す(フォスターペアレンティング)。挿入先は `Builder::place` が決める。
- `select` は現行の仕様と Chromium に合わせ、専用の挿入モードを持たない。中の `option` / `optgroup` / `hr` が前の `option` や `optgroup` を閉じ、`select` と `input` の開始タグが `select` を閉じる。それ以外のタグは中に入る。
- `template` の中身は、要素の子ではなく `Element::content` が指すフラグメントに入る。スクリプトからは `content`、直列化(`innerHTML`)もそちらを見る。
- SVG と MathML の要素は `Element::namespace` で区別する。名前が同じでも HTML の要素としては扱わない(`a`、`title`、`script` など)。SVG の中の `script` は実行しない。MathML は a11y のロールが未対応で、中身だけが出る。
- `document.write` は、パース中に限り対応する。書かれた文字列は、書いたスクリプトが終わってからパーサの入力の現在位置に差し込む(`html::Parser::write`)。**呼び出しの最中にはパースされない**ので、同じスクリプトの続きからは、書いた要素がまだ見えない(Chromium では見える。ホスト操作の中からスクリプトを評価できないための制限)。読み込みが終わったあとの `document.write` は何もしない。
- 未対応: `frameset`。

## キーボードの入力

`Engine::keyboard` が、キーを押す・離すを順に行う。キーは DOM の `key` と `code` で渡す。BiDi 層(`input.rs` の `key_of`)が、WebDriver の文字(文字を出さないキーは私用領域の文字)をそれに直す。`code` は US 配列での位置。

- イベントはプレリュードの `__kasumi.keyDown` / `keyUp` が、フォーカスのある要素(無ければ `body`)に発火する。順序と中身は Chromium で記録したもの(`tests/bidi/keyboard.test.ts`): 文字を打つキーは `keydown` → `keypress` → `beforeinput` → `input` → `keyup`。`keydown` か `keypress` を取り消すと文字は入らず、`beforeinput` を取り消すと `input` が起きない。
- **文字の入力**は、`input`(テキスト系の type)と `textarea` が対象。値はホスト操作で直接書き換える(要素の `value` プロパティを通さない)ので、React のように `value` プロパティを差し替えて変化を見張るフレームワークでも、入力が変化として見える。
- **選択範囲**は部品ごとに値の中の位置で持つ(`selectionStart` / `selectionEnd` / `setSelectionRange` / `select`)。クリックでフォーカスしたときはカレットが末尾、Tab で入ったときは全選択。Backspace、Delete、左右の矢印、Home、End が効く。Shift を押しながらの範囲選択、コピーと貼り付け、IME の変換はまだ無い。
- **`change`** は、打ち込んだ後にフォーカスが外れるとき(`blur` の前)と、Enter のときに発火する。
- **Tab** は、`tabindex` が正のものを先に、残りを文書の順に回る。無効な部品、`tabindex` が負のもの、表示されていないもの(`display: none` など。ホスト操作 `rendered`)は飛ばす。最後の次は文書の外(`body`)に出て、その次で先頭に戻る。起点は、最後にフォーカスかクリックされた要素。
- **Enter**: 1 行の欄では、フォームの送信ボタンがあればそれをクリックし、無くて欄が 1 つだけならフォームを送信する。`textarea` では改行。ボタンとリンクではクリック。
- **スペース**: キーを離したときに、ボタンをクリックし、チェックボックスとラジオボタンを切り替える。
- **フォームの送信**は、`submit` イベント(`SubmitEvent`)を発火するところまで。送信して遷移する部分はまだ無い(#27)。
- 記号キーの `keyCode` は 0 のまま(英数字、スペース、制御キーだけ正しい)。`select` 要素のキー操作はまだ無い。

## kasumi: 拡張

標準の BiDi に無い機能は `kasumi:` プレフィックスのモジュールに置く。

| コマンド | 状態 | 内容 |
| --- | --- | --- |
| `kasumi:accessibility.getTree` | 実装済み | `{ context }` → `{ root: AXNode }` |

`AXNode` は `{ role, name?, value?, properties?, children? }`。`role` は Chromium の内部ロール名(`RootWebArea`, `StaticText`, `heading` …)。無視されるノードは含めない。定義は `tests/support/a11y.ts`。

## 決めてある前提

- ビューポートは 1280x1024、デバイスピクセル比 1。
- `browsingContext.captureScreenshot` はビューポート全体の PNG を返す。縮小とぼかしは比較する側が行う。
- エンジンの内部は `kasumi-engine/src/` のモジュールに分ける。今あるのは `runtime`(エンジンスレッドのイベントループ、ナビゲーションの進行、タイマー)、`net`(URL、HTTP、応答の符号化、文字コードの判定)、`inflate`(DEFLATE の展開)、`html`(トークナイザ、ツリー構築、直列化)、`dom`(アリーナ上のノード木)、`css`(パーサ、セレクタ、メディアクエリ)、`style`(カスケード)、`a11y`、`js`(スクリプトとの橋渡し)、`layout`、`paint`。クレートに分けるのはビルド時間や組み込みの都合で必要になってから。

## 外部クレート

「フルスクラッチ」の境界(#2 の決定)。エンジン本体と、その土台(圧縮の展開、文字コード、画像のデコード、Unicode データ)は自作する。TLS と JavaScriptCore は OS のものを借りる。外部クレートは次の 2 つだけで、どちらも `kasumi-engine` より上の層にある。

| クレート | 使う場所 | 扱い |
| --- | --- | --- |
| `serde_json` | `kasumi-bidi`(BiDi の JSON) | 残す。#35 でバイナリサイズを測り、増分が目立つようなら再検討する |
| `tungstenite` | `kasumi`(BiDi の WebSocket サーバー) | #50(ページのスクリプトから使う WebSocket)で自作に置き換える。フレーム処理は #50 でどのみち自作するので、サーバー側もそれを使い回す。それまでは残す |

土台ごとの方針:

- 圧縮の展開: 自作。下の「圧縮の展開」。
- 文字コード: 読むのは UTF-8 だけ。Shift_JIS、EUC-JP、windows-1252 などの変換表は持たず、`encoding_rs` などのクレートも入れない。UTF-8 以外が宣言されたページも UTF-8 として読み、読めないバイトは U+FFFD にする。宣言(BOM、`Content-Type` の `charset`、`meta` の先読み)は `net/encoding.rs` がブラウザと同じ手順で判定し、UTF-8 以外なら標準エラーに `kasumi: warning: …` を出す。判定とデコードは分けてあるので、表を足すときはデコードだけを差し替える。困るサイトが出たら、そのとき必要な表だけ足すかを改めて判断する。
- Unicode データ: クレートは入れない。今は Rust の標準ライブラリで足りている。行の折り返しは簡易規則(空白で折る、日本語は文字間で折る)。IDNA は必要になってから(#37)。必要になった箇所だけ、簡易規則か小さな表を自作する。
- 画像のデコード(#15、後回し): PNG と JPEG だけ自作する。PNG は自作の inflate を使う。JPEG は、縮小してぼかして比べるだけなので、粗い解像度だけ取り出す軽い実装でよい。WebP と AVIF は対応せず、`Accept` ヘッダーでも名乗らない。どの形式でも寸法だけは読み、レイアウトに反映する。

外部クレートを足したくなったら、release バイナリの増分を添えて `needs-human` の issue にする。

## TLS

TLS は OS が提供する実装を使う。JavaScriptCore と同じく、同梱せずに借りる。

| 環境 | 使うもの | 接続を持つのは |
| --- | --- | --- |
| Linux | システムの OpenSSL(libssl) | kasumi(epoll) |
| macOS / iOS | Network.framework | OS(完了の通知だけを受け取る) |
| Android | Java の `SSLEngine` を JNI 経由で使う(NDK には TLS の C API が無い) | kasumi(epoll) |

- macOS / iOS で Secure Transport を使わないのは、TLS 1.2 までしか対応せず、非推奨だから。Network.framework は TLS だけを切り出して使えず、TCP の接続ごと OS が持つ。
- そのため、エンジンから見えるインターフェースは「暗号化と復号」ではなく**接続**の単位にする: 開く、読む、書く、閉じる、そして「読めるようになった」「書けるようになった」「閉じた」の通知。平文の HTTP も同じインターフェースを通る。HTTP の状態機械はこの上に載り、OS の違いを知らない。
- Linux と Android では、その裏でソケットをイベントループ(epoll)に載せる。macOS / iOS では Network.framework のコールバックをエンジンスレッドへの通知に変換する。
- FFI は `kasumi-js` と同じ形で、専用のクレート(`kasumi-tls`)に閉じ込める。
- 接続を運ぶ実装は 3 つ。Linux / Android 用の epoll(`epoll.rs`)、macOS / iOS 用の Network.framework(`network.rs`)、それ以外の OS 用の「接続ごとにスレッドを立ててブロッキングで読む」実装(`threads.rs`)。どれも形は同じ(エンジンスレッドは通知だけを受け取る)。どの OS でも `RUSTFLAGS="--cfg kasumi_threads"` でビルドすると `threads.rs` になり、CI は Linux でこちらのテストも走らせる。
- **TLS があるのは Linux(OpenSSL、`openssl.rs`)と macOS / iOS(Network.framework)。** それ以外の OS では `https:` のナビゲーションは失敗する(`no_tls.rs`)。
- Network.framework では、TLS は接続の一部として OS が行う(`network.rs` の `SECURES`)。上の層は OpenSSL のときのように TLS を重ねない。コールバックは接続の番号だけを持つブロックで受け、番号から接続を引く(閉じた接続のコールバックは何もしない)。ブロックは外部クレートを使わず、ABI どおりに手で組み立てている。
- macOS / iOS での証明書の検証は、OS が用意した信頼オブジェクトを自分で評価する(`SecTrustEvaluateWithError`)。既定の検証に任せると、拒否の理由が番号でしか分からないため。`acceptInsecureCerts` のときは評価せずに受け入れる。
- macOS では、エンジンスレッドは kqueue で眠る(起こす合図はユーザーイベント、期限は `NOTE_CRITICAL` のタイマー)。ふつうの待ち方だと、バックグラウンドのプロセスのタイマーを OS が数十ミリ秒遅らせる: CI では 10 ms の待ちが約 27 ms になり、ページの `setInterval` が 3 分の 1 の速さになった。
- macOS の CI(pull request のときだけ、Apple Silicon のランナーで走る)が HTTPS のテストを通している。ただし「OS が信頼する証明書を受け入れる」テストは Linux だけ: macOS の信頼はキーチェーンにあり、テストから足すにはシステムを書き換える必要があるため。
- OpenSSL にはソケットを渡さない。届いた暗号文を渡し、送る暗号文を受け取る(メモリ BIO)。接続を運ぶ実装(epoll でもスレッドでも)と独立なので、どちらの上でも同じに動く。Android の `SSLEngine` も同じ形に載る。
- `acceptInsecureCerts` は BiDi のセッションの capability で、エンジンでは `Engine::accept_insecure_certificates` の設定になる。エンジン全体に効き、以後に開く接続から適用される。検証する接続としない接続は、使い回しのプールを分ける。
- 検証するときは、OS が信頼する発行元であることと、証明書が接続先の名前(または IP アドレス)のものであることの両方を確かめる。SNI にはホスト名だけを載せる(IP アドレスは載せない)。
- ALPN は送らない(HTTP/1.1 だけなので)。
- サーバーが TLS の終了通知(close_notify)を送らずに接続を閉じても、エラーにせず本文の終わりとして扱う。ハンドシェイク中に閉じられたら失敗。
- 証明書の検証は OS の証明書ストアに従う。Linux では OpenSSL の既定の場所で、`SSL_CERT_FILE` / `SSL_CERT_DIR` で変えられる(テストはこれで自己署名の証明書を信頼させている)。OS に登録された独自のルート証明書もそのまま信頼される。
- クライアント証明書は、ファイルで渡す方法と、OS の証明書ストアにあるものを使う方法の両方を、同じ仕組みの上に載せられる。
- OS ごとに対応する暗号やエラーの出方が違うので、テストは各 OS で走らせる必要がある。

## 圧縮の展開

- `Accept-Encoding` で名乗るのは `gzip, deflate` だけ。サーバーは名乗った方式からしか選ばないので、Brotli と zstd の応答は来ない。Chromium は `gzip, deflate, br, zstd` を名乗るので、リクエストヘッダーには差がある。困るサイトが出たら Brotli を足す(固定辞書が約 120KB ある)。
- 展開(inflate)は自作する。OS と連携する利点が無く、FFI を増やさずに済むため。PNG のデコードでも同じ実装を使う。実装は `inflate.rs`(ネットワークに依存しない)。入力がどこで分割されて届いても続きから処理できる。
- gzip と zlib の包みを解くのは `net/coding.rs`。細かい挙動は Chromium で確かめたものに合わせてある: 途中で終わったストリームは展開できたところまでを使う(エラーにしない)、データの後ろのチェックサムは検証しない、`deflate` は zlib ヘッダーの有無どちらも受け付ける、知らない名前の符号化は本文をそのまま使う、壊れたデータはナビゲーションの失敗(Chromium の `ERR_CONTENT_DECODING_FAILED`)。
- 複数の符号化を重ねた応答(`Content-Encoding: gzip, gzip` など)は未対応で、ナビゲーションの失敗になる。
- WebSocket の permessage-deflate は名乗らない。

## JavaScriptCore のリンク

`crates/kasumi-js/build.rs` が決める。macOS / iOS はシステムのフレームワーク、Linux は `pkg-config` で `javascriptcoregtk-4.1`。それ以外(Android など)は `KASUMI_JSC_LIB_DIR` で自前ビルドを指す。

## レイアウトと描画

`browsingContext.captureScreenshot` が呼ばれたときだけ、スタイル計算 → レイアウト → 描画 → PNG 化を最初から行う。結果は保持しない。`origin: "document"` は文書全体(幅はビューポート、高さは中身まで)を、`clip` は矩形か要素の箱で切り出した部分を返す。ビューポートの絵は文書がスクロールされた位置のもので、`clip` の矩形はその絵の中の座標。文書全体の絵では、固定された箱は今見えている位置(スクロール位置を足したところ)に描く。

- `layout.rs`: 出力は塗りつぶす矩形の列。各ボックスは自分の枠の左上を原点に矩形を作り、親が配置する。
  - ブロックとインラインのフロー(幅の決定、余白の相殺(負のマージンを含む。`Margin` が正の最大と負の最大を別々に持つ。フロート・`overflow` で切る箱・inline-block・絶対配置の箱は、子の余白を外に通さない)、自動マージン、行の折り返し、`min-` / `max-` の寸法)
  - flex コンテナ(伸縮、折り返し、主軸と交差軸の揃え、`gap`、自動マージン、縦方向)。縦方向は、高さ(`height`、または中身より大きい `min-height`)の余りを `flex-grow` の比で配る。縮める方(`flex-shrink`)と `flex-basis` は縦方向では見ていない
  - 表の自動レイアウト(列幅は中身から決め、幅の指定があれば比例配分。`border-collapse`、`border-spacing`、`caption`、`colspan`、`rowspan`、セルの `vertical-align`)
  - grid コンテナ。列と行の指定(px / % / fr / `repeat()` / `minmax()` / `auto-fill`、`min-content` / `max-content` / `fit-content()`)、`gap`、自動配置(§8.5 の順。`grid-auto-flow` の `column` と `dense`)、テンプレートの外の暗黙の列と行(`grid-auto-columns` / `grid-auto-rows`)、線の番号・`span`・名前での配置(`grid-template-areas`、`[名前]`)、`justify-items` / `justify-self` / `place-items` / `place-self`。名前は、スタイル計算のときにコンテナの `Grid` を引いて線の番号に直す(`grid_placement`)ので、レイアウトは番号しか知らない。行の `fr` はコンテナの高さが決まっているときだけ分け合い、そうでなければ中身の高さ。`min-content` は一番長い単語の幅で近似する。幅が足りないときに `auto` の列を縮めること、テンプレートより前(線 1 より手前)の暗黙の列、`subgrid`、`masonry` は無い
  - `position: relative` のインラインの箱は、その語と中の箱を 1 つの層にして `z-index` とずらしを効かせる(`inline_items`)。インラインの箱自身の背景・枠・padding・横の margin は、箱の始まりと終わりを行の中の項目(`Inline::Start` / `Inline::End`)にして扱う: 左右の縁は行の中で幅を取り、背景と枠は箱がある行ごとに、文字の上 0.9em から下 0.25em までの範囲に padding と枠を足した矩形として描く(行の高さには効かない)。行をまたぐ箱は、最初の行にだけ左の縁、最後の行にだけ右の縁が付く。外側の箱を先に描く。`box-decoration-break` と、インラインの箱の当たり判定(語の無い padding の部分)は無い
  - 行の中の縦位置: 行は「ベースラインより上」と「下」の最大から高さを決める。箱のベースラインは、中の最後の行のもの(無ければ下端)。`vertical-align` の `top` / `middle` / `bottom` / `text-top` / `text-bottom` / 長さ
  - `position: relative` / `absolute` / `fixed`
  - float は簡易版。フロートを現在位置の左右に置き(入らなければ先に終わるフロートの下へ)、横にある行を短くする。後続のブロックの中の行にも、フロートの位置を子のフローに渡して効かせる(`Layout::ambient`)。独自の整形コンテキストを持つブロック(`overflow` が `visible` でないもの、flex、grid、表)はフロートの横に幅を縮めて置く
  - フォーム部品は Chromium の既定寸法を持つ置換要素として扱い、値やチェックの有無を塗り分ける
  - 重なりの順序: 位置指定された箱(と `opacity` が 1 未満の箱)は、自分の矩形を「レイヤー」にする。`z-index` を持つものは重ね合わせコンテキストで、中のレイヤーを抱え込む。最後に `Layout::stack` が、コンテキストごとに「負の `z-index` → フローの中身 → その他を `z-index` と木の順」で矩形を並べ替える。要素の位置を記録する矩形(`Rect::area`)も一緒に並ぶので、クリックのヒットテスト(`layout::hit`)も同じ順序に従う
  - 装飾: `border-radius`(背景は角を丸めて塗り、四辺が同じ枠線は輪として塗る)、`opacity`(矩形ごとに透明度を掛ける近似)、`box-shadow`(外側の最初の影を、ぼかしの幅に広げた数枚の半透明の矩形で)、枠線の `dashed` / `dotted` / `double`(線の濃さを下げる)、下線と取り消し線
  - 箱ごとのスクロールと `overflow` による切り抜き(#67)は未実装
- **文字はグリフとして描かない。** 単語ごとに、文字種ごとの平均字幅(Chromium で実測した値)から幅を決め、x ハイトの帯を文字色の半透明で塗る。縮小してぼかすと、文字のある場所と濃さが Chromium とおおよそ合う。フォントファイルは読まない。
- 画像はまだデコードしない。寸法だけ確保して灰色で塗る。デコードの方針は「外部クレート」。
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
- プレリュードは全コンテキストが起動時に評価するので、そこで作るものと動かすものがコンテキストあたりのメモリになる。要素ごとのインターフェースやユーザーの操作のように、使わない文書が多いものは、最初に使われたときに作る関数(`interfaceOf`、`user`)の中に置く。内訳は「並列と I/O」。
- コレクション: プレリュードの中ではノードの列は配列(`childrenOf`、`elementsOf`、`queryAll`)。スクリプトには `NodeList` / `HTMLCollection` を渡す。添字と名前でのアクセスのために `Proxy` で、ライブなものは文書の改訂番号(`Document::revision`)が変わっていたら読み直す。`children` / `childNodes` などは、同じノードからは同じオブジェクトを返す。
- 属性は修飾名(`xlink:href`)と値の組で持つ。名前空間を持つ属性(SVG の中にパーサが置いた `xlink:*` / `xml:*` / `xmlns`、スクリプトが `setAttributeNS` で置いたもの)だけ、`Element::attribute_namespaces` に修飾名ごとの名前空間を別に持つ。`getAttribute("xlink:href")` やセレクタは修飾名で引くので、名前空間を知らなくてよい。
- 木の変更は、プレリュードの `insert` / `detach` / `replaceAll` / `setData` と `setAttribute` / `removeAttribute` を必ず通す。`MutationObserver` への記録、スクリプトが挿入した `script` 要素の実行、`on*` 属性の反映がここに掛かっている。**パーサが読み込み中に足すノードはここを通らないので、`MutationObserver` には見えない。**
- イベントハンドラ: `onclick="..."` などの属性は、最初に必要になったとき(そのイベントが届いたとき、プロパティが読まれたとき)にコンパイルする。スコープは要素 → フォーム → 文書。`window.onload = fn` は、グローバルオブジェクトに定義しておかず、スクリプトが作った普通のプロパティをイベントの配送時に読む(グローバルオブジェクトのプロパティはコンテキストごとのメモリが大きいため)。そのため `"onload" in window` は、設定するまで false(Chromium は true)。要素の `on*` プロパティは、よく使われる 20 種類だけを持つ。
- `select` の選択状態は、`option` ごとに `Element::checked` に持つ(チェックボックスと同じ欄)。どれが選ばれているかは `Document::selected_options` が決め、a11y・フォームの送信・`:checked`・スクリプトが同じものを見る。
- レイアウトの結果は、`getBoundingClientRect`、`offset*`、`client*`、`getComputedStyle` から見える。呼ばれたときにレイアウトし、結果は文書が変わるまで `Page::layout` が保持する。インライン要素の矩形は、その要素(と子孫)の単語や箱の矩形を行ごとにまとめたもの(`layout::boxes`)で、`getClientRects` は行ごとに 1 つ、`getBoundingClientRect` はその全体を返す。高さは文字の高さではなく行の高さ。`getComputedStyle` が返すのは、エンジンが算出しているプロパティだけ(それ以外は空文字列)で、`length` と添字で列挙できるのもそのプロパティ(`prelude.js` の `COMPUTED_PROPERTIES`。`style.rs` の `resolved` に足したらここにも足す)。`getBoundingClientRect` と `getClientRects` はビューポートからの位置(文書のスクロール位置を引いたもの。固定された箱は引かない)、`offsetTop` などは文書の中の位置。`scrollTop` / `scrollHeight` などでスクロールするのはルート要素(`document.scrollingElement`)だけで、ほかの要素の `scrollTop` は常に 0、`scrollHeight` は `clientHeight` と同じ。
- `IntersectionObserver`(#91 の決定): 交差は、ビューポート(または `root` の要素の箱)と対象の箱が実際に重なっているかで決める。Chromium は描画の機会ごとに調べるが、kasumi にはそれが無いので、イベントループがタイマーを進めるところ(`runtime.rs` の `check_observers`)で、**監視している対象がある文書が、前回調べたときから変わっていたか、スクロールされていたときだけ**レイアウトして調べる。監視が無い文書は、このためにレイアウトしない。`observe()` は文書が変わっていなくても 1 回調べさせる(最初の通知は必ず来る)。`overflow` による切り抜き(#67)は見ない。Chromium に合わせた点: 比率がいちばん小さいしきい値に届かなければ `isIntersecting` は false、`rootBounds` の辺は整数に丸める。複数のオブザーバーが呼ばれる順は Chromium でも一定しないので、監視を始めた順にしてある。
- `Range` / `Selection` / `TreeWalker` / `NodeIterator` は、プレリュードだけで持つ(最初に使われたときに作る `makeRanges`)。境界点はノードとオフセットの組で、木の順序は根からの添字の列を比べて決める。生きている範囲とイテレータは `WeakRef` で覚えておき、木の変更の関数(`insert` / `detach` / `replaceAll` / `setData` と `innerHTML`)から、DOM §5.5 のとおりに境界点を動かす。1 つも作られていない文書では、この確認は `rangeApi` が `null` かどうかの 1 回だけ。パーサが足すノードは(`MutationObserver` と同じく)ここを通らない。選択は文書に 1 つで、範囲 1 つと向きを持ち、変わると `selectionchange` をタスクで 1 回送る。入力欄の中の選択(`selectionStart` など)とはまだ繋がっていない(#151)。範囲の箱(`getClientRects`)のために、レイアウトは単語の矩形に、どのテキストノードの単語かを覚えている(`Rect::text`。当たり判定に使う `area` はこれまでどおり親の要素)。テキストの一部だけが範囲に入るときは、そのテキストの行ごとの箱を文字数で按分する(字幅がすべて同じとみなす近似)。
- スクリプトが箱を聞く操作(`rect` / `computed`)は、計算済みのスタイルとレイアウトが今の文書のものなら、スタイルシートを読み直さずにそれを使う(`Page::laid_out_now`)。
- `ResizeObserver`: `IntersectionObserver` と同じ時機(`check_observers`)に、同じ文書の変化の検出に載せて調べる。1 回の確認では、大きさを先に、交差をあとに知らせる(描画の更新の順)。大きさは、枠の箱(`getBoundingClientRect` と同じ箱)から、算出したパディングと枠線を引いて求める。インラインの箱(置換要素を除く)と、描画されない要素は 0x0。Chromium に合わせた点: 監視を始めた対象は、大きさが 0x0 でも最初の 1 回は必ず知らされる。同じ `box` でもう一度 `observe()` しても何も起きない。コールバックが大きさを変えたら、同じ確認の中で 3 回まで知らせ直し、それ以上は次のイベントループに回す(仕様の「深さ」による打ち切りと `ResizeObserver loop` のエラーは無い)。SVG の図形(`getBBox` の大きさ)は見ない。

パーサは `</script>` ごとに止まり、その時点までの木に対してスクリプトを実行する(`runtime.rs` の `advance`)。外部スクリプトと `defer` に対応。`type="module"` は未対応。`async` の付いたスクリプトと、スクリプトが文書に挿入した外部スクリプト(`src` 付きの `script` 要素)は、パーサを止めずに取得し、**届いた順に**実行する(`Page::inserted_scripts` → `Runtime::start_scripts`)。実行のあとその要素に `load`、取得できなければ `error` を送る。アドレスは準備した時点(挿入したとき、または挿入済みの要素に `src` を付けたとき)のものを使う。`DOMContentLoaded` はこれらを待たず、ウィンドウの `load` と `wait: "complete"` は待つ。文書が置き換わったあとに届いたものは捨てる(レルムの番号で見分ける)。タイマーは実時間で動く。期限が来たタイマーは、1 つずつ別々の呼び出しで実行する(`__kasumi.runTimers` が 1 つ実行して戻り、同時に期限が来ていたものが残っていればエンジンがすぐ呼び直す)。JavaScriptCore はいちばん外側の呼び出しが戻るときにマイクロタスクを流すので、タイマーとタイマーの間でマイクロタスクが走る。`MessagePort` に届くメッセージも、遅延 0 のタイマーと同じ列に 1 つずつ載せる。`script.evaluate` / `script.callFunction` の `awaitPromise` は必須の引数として受け取るが、Promise は待たない(#18)。

## テストの種類

| 場所 | 何を確かめるか |
| --- | --- |
| `tests/bidi/` | BiDi コマンド・イベント単体の振る舞い |
| `tests/golden/` | 各フィクスチャを開いた直後の a11y ツリーと画像が Chromium と一致するか |
| `tests/scenarios/` | エージェントの一連の操作(開く → 探す → クリック → 遷移先を見る)が通るか |
| `tests/support/*.test.ts` | 比較ロジック自体 |

## ページを開いてから a11y ツリーが出るまで

1. `net::http` が本文を取得する(届くまでの間、エンジンスレッドは他の仕事をする)。
2. `html` がトークン列にし、ツリー構築で `dom::Document` を作る。HTML Standard §13.2 のサブセットで、未対応の範囲は `html/mod.rs` の冒頭に列挙してある。
3. `style` 要素と、取得済みの `<link rel="stylesheet">`(`@import` を含む)を `css` がパースする。
4. `style::compute` が UA スタイルシートと合わせてカスケードし、要素ごとの算出値を出す。算出しているのは、a11y とレイアウトが使うプロパティだけ(`display`、`visibility`、フォントの大きさと太さ、色、背景色、余白、枠線、幅と高さなど)。
   - 規則は、セレクタの右端の複合セレクタが要求する id / クラス / タグ名で索引を作り、要素ごとに候補だけを照合する。カスケードの順序は「オリジンと重要度 → レイヤー(`@layer`)→ 詳細度 → 出現順」。
   - `@supports` は「Chromium が対応しているか」を答える。プロパティと値の一覧は持たないので、他のエンジンのベンダープレフィックスが付いたものだけを非対応とみなす近似(`css/supports.rs`)。
   - `@container`(#80): 規則は、囲んでいる `@container` の条件(`css::ContainerQuery`)を持つ。条件にはコンテナの大きさが要るので、**スタイル計算 → レイアウト → スタイル計算**の順に 2 回計算する(`Page::styles`)。1 回目は `@container` の中の規則を効かせずに計算し、その結果でレイアウトして、コンテナ(`container-type` が `inline-size` / `size` の要素)の内容領域の大きさを取る。2 回目はその大きさで条件を判定する。2 回目が走るのは、`@container` の規則とコンテナの両方がある文書だけ。2 回目は文書全体を計算し直す(コンテナの中だけに絞ってはいない)。1 往復だけなので、クエリの結果で大きさが変わるコンテナが入れ子になっていると、内側の判定は 1 回目の大きさのまま。条件は幅と高さ(`min-` / `max-`、範囲の書き方、`and` / `or` / `not`)だけで、`style()` や `orientation`、コンテナ相対の単位(`cqw` など)は無い。
   - カスタムプロパティ(CSS Variables): 要素ごとの値の表は `Styles::custom` に持ち、自分で設定していない要素は親の表をそのまま共有する(`Rc`)。値の中の `var()` は設定した要素のところで置き換えておく。普通のプロパティの `var()` は、カスケードの順に並べる前に宣言ごと置き換える(`substitute_declarations`)。値が決まらない `var()`(未定義でフォールバックも無い、循環している)を含む宣言は、仕様どおり `unset` として扱う。名前は大文字と小文字を区別する。`@property` と、`getComputedStyle().getPropertyValue("--x")` は無い。
   - 書体が総称の `monospace` だけのとき、既定の文字の大きさは 16px ではなく 13px(Chromium の挙動)。`Style::size_origin` が大きさの出どころを覚えていて、キーワード(`medium` など)は書体に合わせて引き直し、キーワードや相対値に対する相対値(em、%)は書体が monospace に変わるときに 13/16 倍(戻るときは逆)にし、長さ(px、rem)で決まった大きさとその子孫は変えない。このため `font-family` も `font-size` と一緒に先に当てる。
   - `font` の一括指定は、大きさだけを `font-size` と同じ順番で先に決め(em の基準になるため)、太さ・書体・行の高さは他の宣言と同じ順番で当てる(`font_shorthand`)。書体が無いなど正しくない値は全体を無視する。システムフォント(`caption` など)は既定の大きさの sans-serif にする。単位の無い `line-height` は倍率のまま継承し、要素ごとの文字の大きさに掛ける。
   - `::before` / `::after` / `::marker` の `content` は、要素とは別に `Styles::generated` に持つ。カウンタ(`counter-reset` / `counter-increment` / `counter()` / `counters()`、リストの暗黙の `list-item`)と引用符の深さ(`open-quote` など、`quotes`、言語ごとの既定)は、全要素のスタイルが出たあとに木を文書順にたどって解決する(`resolve_generated`)。疑似要素自身の `counter-increment` / `counter-reset` は、その要素の子として扱う。カウンタの書式は定義済みのもの(decimal、decimal-leading-zero、roman、alpha / latin、lower-greek、disc / circle / square、none)だけで、`@counter-style` は持たない。a11y は生成された文字を `StaticText` として出す。レイアウトでは、`::before` / `::after` の箱とその中の文字に、文書の節の数より先の番号を仮の `NodeId` として振り(`layout.rs` の `Origin`)、要素の子の前後に普通の箱として並べる。`content` が空でも箱はできる。当たり判定では元の要素に戻す。
   - 算出結果は `Page::styles` がキャッシュする。キーは、文書の改訂番号(`Document::revision`。DOM を変えるメソッドがすべて更新する)、届いたスタイルシートの数、フォーカスと `:target`。DOM を変える経路を `Document` の `&mut self` メソッド以外に作らないこと。
5. `a11y::build` が DOM と算出値から `AxNode` の木を作る。ロールは Chromium の内部ロール名。

入力欄の `pattern` に値が合うかどうかだけは、a11y ツリーを作る前にスクリプトエンジンに評価させる(`__kasumi.syncPatterns` → `Page::pattern_mismatch`)。正規表現エンジンを Rust 側に持たないため(#84 の決定)。`pattern` を持つ入力欄が無ければ何もしない。

a11y ツリーはレイアウトの結果を使っていない(レイアウトはスクリーンショットのときだけ走る)。テキストの行は `display` から近似している(`a11y/text.rs`)。ブロックレベルの箱の開始と終了を行の区切りとみなし、空白の畳み込みと行頭・行末の空白の除去を行う。

スタイルは `kasumi:accessibility.getTree` のたびに計算し直す(キャッシュは無い)。要素数 × ルール数の総当たりなので、大きなページで遅くなったら索引を入れる。

Chromium の a11y ツリーについて実験で分かった規則は `docs/chromium-a11y.md` にまとめてある。
