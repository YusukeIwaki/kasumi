# プロトコルのアーキテクチャ(エンジンの外)

クライアントから `kasumi_engine::Engine` に届くまでの話。`Engine` の中は [engine.md](engine.md)。

- 何に対応しているか(コマンドとイベントの一覧、状態)は [features.md](features.md)。ここには仕組みと、Chromium や仕様との細かい違いを書く。
- **あるべき形を書く。** 今の実装がそれと違うところは「未実装」と書き、最後の「あるべき形と現状の差」にまとめる。実装を変えたら、同じコミットでこの文書を直す([AGENTS.md](../AGENTS.md))。
- 層は今の 3 つより増やさない。プロトコルを足すのは、同じ階層に並べることで行う。

## 層

```
 クライアント (テスト, Puppeteer などの BiDi クライアント, エージェント)
        │ WebSocket (テキスト)
┌───────▼────────┐
│ kasumi (bin)   │ トランスポート。ソケットを開き、テキストを運ぶ
├────────────────┤
│ kasumi-bidi    │ 翻訳。BiDi の JSON ⇄ Engine のメソッド / Event
├────────────────┤
│ kasumi-engine  │ ブラウザ本体。プロトコルを知らない(engine.md)
└────────────────┘
```

依存は上から下への一方向。

| クレート | 責務 | 持ち込まないもの |
| --- | --- | --- |
| `kasumi` | CLI、WebSocket サーバー、接続ごとのスレッド | プロトコルの解釈、ブラウザの状態 |
| `kasumi-bidi` | `Session::handle_message(&str) -> Outcome` と `Session::handle_notice(Notice) -> Outcome`。コマンドの検証、エラーコード、購読の管理、値の直列化 | ソケット、ブラウザの振る舞い |

「翻訳」の層に置いてよいのは、**そのプロトコルの形**だけ: 引数の検証、エラーコードへの対応づけ、JSON の組み立て、購読。ブラウザの振る舞い(何が起きるか、いつまで待つか、どの要素か)は置かない。BiDi 層に書いた振る舞いは、ほかのアダプタからは使えなくなる。エージェント向けの機能(スナップショット、ref での操作、落ち着くまで待つこと)もエンジンのもので、アダプタはそれを呼ぶだけにする(未実装: #175、#176、#177)。

## エンジンとの境界

入口は `Engine` のメソッド、出口は `Event` だけ。`Engine` は `Clone + Send` のハンドルで、どのスレッドから呼んでもよい。

| BiDi | `Engine` |
| --- | --- |
| `session.new` の `acceptInsecureCerts` | `accept_insecure_certificates` |
| `session.new` の `proxy` | `set_proxy` |
| `browsingContext.create` / `close` / `getTree` | `create_context` / `close_context` / `contexts`、`context` |
| `browsingContext.navigate` / `reload` / `traverseHistory` | `navigate` / `reload` / `traverse_history` |
| `browsingContext.captureScreenshot` | `screenshot` |
| `script.*`、`browsingContext.locateNodes` | `call_helper` / `call_helper_later`、`context_of_realm` |
| `input.performActions` / `releaseActions` | `pointer` / `keyboard_with_clipboard` / `center` / `scroll_into_view` / `release_input` |
| `storage.*` | `cookies` / `set_cookie` / `delete_cookies` |
| `kasumi:accessibility.getTree` | `accessibility_tree` |
| `kasumi:agent.snapshot` | `snapshot` |
| `browsingContext.*` のイベント | `subscribe` で受ける `Event`(名前は 1 対 1) |

- **通信を待つメソッドは、結果をコールバックで返す**(`navigate`、`reload`、`call_helper_later`)。それ以外は呼び出したスレッドが返事を待つ(エンジンスレッドはすぐ返すので短い)。
- コールバックと `subscribe` のリスナーは**エンジンスレッドで**呼ばれる。中でブロックしない。アダプタは自分のスレッドのキューに積むだけにする。
- 識別子の対応:

  | BiDi | エンジン |
  | --- | --- |
  | `browsingContext` の id | `ContextId`(そのまま) |
  | realm の id | `realm-<ContextInfo::realm>`。Document が替わるたびに新しくなる |
  | `sharedId` | 「realm の番号.ノードの id」。ナビゲーションの前のものは `no such node` |
  | `navigation` の id | `NavigationInfo::navigation`(そのまま) |
  | `userContext` | 常に `"default"`(user context を分けるのは未実装: #157) |

## トランスポート(`kasumi`)

接続ごとに、読むスレッドと、`Session` を動かして書くスレッドを持つ。`Session` のスレッドは、クライアントからのメッセージとエンジンからの通知(`Notice`: `Event`、後から返るコマンドの結果)が届いた順に並ぶ 1 本のキューを処理する。そのため、イベントはコマンドの応答を待たずに送られ、`navigate` が終わっていなくても次のコマンドを受け付ける。

- ナビゲーションのイベントは、それを待っていた `navigate` の応答より先に送る。小さい通知の直後に応答を書いても ACK 待ちにならないように、受け付けた BiDi 接続に `TCP_NODELAY` を設定する。設定に失敗したら標準エラーに記録し、接続はそのまま使う。ページの HTTP 接続には影響しない。
- エンジンは 1 プロセスに 1 つで、すべての接続(セッション)が同じ `Engine` を共有する。

## BiDi の `Session`(`kasumi-bidi`)

`Session` は 1 つの接続の BiDi の状態(セッションが始まっているか、購読)だけを持つ。BrowsingContext や realm の状態は持たず、毎回エンジンに聞く。モジュールごとのコマンドは `modules/` に 1 ファイルずつある。

### 待つこと

- `wait: "complete"` は仕様どおり `load` で返す。Chrome と Firefox の BiDi も同じ。
- 「通信が落ち着くまで待つ」(Puppeteer の `networkidle0` など)は BiDi の機能ではなく、クライアントが `network.*` イベントで未完了のリクエストを数えて実現している。BiDi には独自の待機コマンドを足さず、`network.beforeRequestSent` / `responseCompleted` / `fetchError` を仕様どおりに送ることで、既存のクライアントの待ち方がそのまま働くようにする(未実装: #53)。
- エージェント向けの「落ち着くまで待つ」はエンジンの機能として作り、アダプタから呼ぶ(未実装: #177)。

### コマンドごとの細部

- `session.new`: `alwaysMatch` と `firstMatch` の候補を合わせ、対応できる最初の組の `acceptInsecureCerts` と `proxy` を使う。どちらもエンジン全体で共有し、以後のリクエストに適用する。`session.end` で証明書検証あり・直接接続に戻る。
  - 例として `capabilities.alwaysMatch.proxy` に `{"proxyType":"manual","httpProxy":"proxy.example:8080","sslProxy":"proxy.example:8080","noProxy":["localhost","127.0.0.1"]}` を渡す。応答の `capabilities.proxy` に採用した設定が入る。
  - `httpProxy` は HTTP 用、`sslProxy` は HTTPS 用の HTTP プロキシ。形式はホスト名と任意のポート(省略時は順に 80、443)。認証情報は未対応。`noProxy` にはホスト名、`.example.org` のようなドメイン、または全件を表す `*` を指定できる。指定のない方式と `proxyType: "direct"` は直接接続。SOCKS、PAC、システム設定、自動検出には対応しない。
- `browsingContext.navigate`: `http:`、`https:`(Linux と macOS / iOS)、`about:blank`。Chromium と同じく現在の Document を基準にはせず、相対 URL は `invalid argument`。IDNA、IPv6、`file:`、認証情報つきの URL は未対応で `unknown error`。`wait` の省略時は `none`。進行中のナビゲーションがある BrowsingContext で新しく始めると、前のものを待っていた `navigate` は `unknown error`。
- `browsingContext.reload`: `ignoreCache` は受け取るだけ(キャッシュが無いので常に取り直す)。引数が不正なら、仕様どおり何もせず `invalid argument`(Chromium は再読み込みしてからエラーを返す)。
- `browsingContext.getTree`: iframe の子の BrowsingContext を入れ子で返す。`root` があればその BrowsingContext(iframe でもよい)を根にした木だけを返し、根には親の id が付く。無い id は `no such frame`。`maxDepth` より深い子は `children: null`。
- `browsingContext.captureScreenshot`: `origin` は `viewport` / `document`、`clip` は `box` / `element`。`format` は受け取るだけで常に PNG。撮る範囲が空なら `unable to capture screen`。
- `browsingContext.locateNodes`: `css`、`accessibility`、`innerText`。`xpath` と `context` は `unsupported operation`。下の「スクリプトの値の受け渡し」。
- `script.evaluate` / `script.callFunction` / `script.disown` / `script.getRealms`: `awaitPromise: true` なら、Promise(Chromium と同じく `then` を持つもの全般)が決着するまで応答を待つ。待っているあいだも他のコマンドは処理される。Document がナビゲーションで入れ替わると `unknown error`、BrowsingContext が閉じられると `no such frame` で終わる。サンドボックスは未対応。
- `storage.getCookies` / `setCookie` / `deleteCookies`: cookie は分割しない(partitioned cookie は未対応)。`partition` に `sourceOrigin` があれば、Chromium と同じく「そこには何も無い」として扱い、`setCookie` は `unsupported operation`。
  - Chromium に合わせた点: 属性の無い cookie の `sameSite` は `"none"` と報告する。ドメイン全体の cookie は `domain` を先頭の `.` つきで表し、フィルターもその表記で比べる。
  - 仕様のとおりにして Chromium と違う点: 引数の型が違えば `invalid argument`、知らない `userContext` は `no such user context`(Chromium は空の結果や別のエラーを返す)。`SameSite=None` で `Secure` でない cookie の `setCookie` は `unable to set cookie`(Chromium は成功を返して何も保存しない)。
  - Web Storage を読むコマンドは無い(仕様に無い)。`script.evaluate` で読む。
- `input.performActions` / `input.releaseActions`: 下の「入力の翻訳」。

### イベント

`Event` と BiDi のイベントは 1 対 1 で、`events.rs` が JSON にする。

- Document を替えるナビゲーション: `navigationStarted` → `navigationCommitted` → `domContentLoaded` → `load`。`navigationStarted` の URL は頼まれたもの、以後はリダイレクトで行き着いた先。
  - テスト用の `clickAndWaitForLoad` は入力を送る前に待機を始め、対象のコンテキストの新しい `load` と `releaseActions` の応答が両方届くと返る。`navigationStarted` も購読していれば、その通知で得た最初のナビゲーション ID と照合する。
- フラグメントだけのナビゲーションと、同じ Document の中の戻る・進む: `fragmentNavigated`。
- `history.pushState` / `replaceState`: `historyUpdated`。
- 中止は `navigationAborted`、失敗は `navigationFailed`。iframe の子の BrowsingContext が破棄されると `contextDestroyed`。`contextCreated` の時点の URL は、Chromium と同じく `about:blank`。

### ログイン状態の復元

`storage.getCookies` が返す各 cookie を新しいセッションの `storage.setCookie` に渡してから対象サイトを開く。`HttpOnly` の cookie も復元できる。`localStorage` は対象のオリジンで `script.evaluate` を使い、`Object.entries(localStorage)` で取り出した各組を `setItem` で戻す。初期表示で値を使う場合は再読み込みする。`tests/scenarios/cookie-session.test.ts` はこの手順を別プロセスで確かめる。ブラウザは状態をディスクに保存しない。

### 入力の翻訳

プレーンテキストのクリップボードは BiDi セッション内のタブで共有し、セッション終了時に破棄する。OS のクリップボードにはアクセスしない。

`input.rs` は `performActions` を `Engine::pointer` / `keyboard_with_clipboard` の列に直すだけで、何が起きるか(どの要素に、どのイベントが、どの順で)はエンジンが決める([engine.md](engine.md) の「入力」)。

- 要素を基準にした移動(`origin` が要素)は `Engine::center` で座標にしてから渡す。
- キーは、WebDriver の文字(文字を出さないキーは私用領域の文字)を DOM の `key` と `code` に直す(`key_of`)。`code` は US 配列での位置。
- `wheel` ソースの `scroll` アクション: `origin: "pointer"` は仕様どおり `invalid argument`。`duration` の時間はかけない。
- `none` ソースの `scrollIntoView` アクション(#104): `Engine::scroll_into_view`。存在しない `sharedId` は `no such node`、レイアウトされていない要素は `pointerMove` と同じ `move target out of bounds`(WebDriver の手順では `element not interactable` だが、BiDi にこのエラーコードが無いため)。chromium-bidi にまだ無いアクションなので、基準は仕様と、`Element.scrollIntoView()` の Chromium での結果(`fixtures/js-scroll`)。
- `move target out of bounds` になるのは、Document の左上より手前の点と、レイアウトされていない要素だけ。ビューポートの外の点は受け付ける(仕様ではエラー。エンジンがビューポートの外もクリックできるようにしているため)。
- `pointerMove` の `duration` は待たずに飛ぶ。`pause` の `duration` は `Session` のスレッドが待つ(未実装: 待つのはエンジンの仕事で、アダプタのスレッドを止めない形にする。#201)。

## スクリプトの値の受け渡し

オブジェクトやノードは realm の外に出せないので、BiDi の RemoteValue への直列化と LocalValue からの復元は、**realm の中で動く JavaScript**(`kasumi-bidi/src/modules/script.js`)が行う。

- エンジンが用意するのは、プロトコルを知らない口 1 つだけ: `Engine::call_helper(context, helper, argument, script)`。`helper` は関数を返すスクリプトで、realm ごとに 1 回だけ評価され、ページのスクリプトからは見えない。`script` を渡すと、それをクラシックスクリプトとして評価し、完了値(または投げられた値)を関数に渡す。関数の戻り値(文字列)がそのまま返る。
- BiDi 層はコマンドを JSON にしてこの関数に渡し、返ってきた JSON を応答にする。別のプロトコルを足すときは、自分の関数を持ち込めばよい。
- 後から答えるコマンド(`awaitPromise`)は `Engine::call_helper_later` を使う。ヘルパーはトークンを受け取り、すぐ答える代わりに `__kasumi.later(token, promise)` を呼んで `undefined` を返せる。Promise が決着すると、その値がヘルパーの答えとしてエンジンスレッドから届く。エンジンは Promise の中身を知らず、直列化はヘルパーが realm の中で行う。
- クライアントが持つハンドル(`resultOwnership: "root"`)の表は、この関数のクロージャにある。realm と一緒に消える。
- ノードの `sharedId` は、エンジンが公開する `__kasumi.nodeId` / `__kasumi.node` で id とノードを行き来する。
- `maxObjectDepth` の既定は null(無制限)、`maxDomDepth` の既定は 0。同じオブジェクトが 2 回出てきたら、2 回目は `internalId` で 1 回目を指す。
- Chromium と違うところ: Proxy は見分けられないので `object` になる。

`browsingContext.locateNodes` も同じ関数の中で探す。

- `css` は `querySelectorAll`、`innerText` は仕様の手順どおり(文字を含むいちばん深い要素)。`innerText` の `matchType` の既定が `full` であることは Chromium に合わせてある。ロケータは `innerText` と同じ描画用テキストを検索する。表示されていない要素を直接指定したときも、DOM のゲッターが代わりに返す `textContent` は検索しない。
- `accessibility` はエンジンに聞く(`__kasumi.accessible`): a11y ツリーを作り、ロールと名前が一致するノードの元の要素を返す。ロールと名前は `kasumi:accessibility.getTree` に出るものと比べるので、エージェントがツリーで見たロールと名前を、そのまま指定できる(#24)。ツリーに出ない要素は見つからず、ロールは `image` のように Chromium の内部名になる(ARIA の `img` ではない)。Chromium の BiDi も同じ(実機で確認済み)。
- 未実装: 要素を探すことはブラウザの振る舞いなので、探す手順はエンジンに置き、BiDi 層はロケータの形を直して結果を直列化するだけにする。今は `css` と `innerText` の手順が `script.js` にある(#200)。

## kasumi: 拡張

標準の BiDi に無い機能は `kasumi:` プレフィックスのモジュールに置く。標準モジュールに独自のコマンドやフィールドを足さない。

| コマンド | 状態 | 内容 |
| --- | --- | --- |
| `kasumi:accessibility.getTree` | 実装済み | `{ context }` → `{ root: AXNode }` |
| `kasumi:agent.snapshot` | 実装済み | `{ context }` → `{ snapshot: string }`。エージェント向けスナップショットの YAML。作り方は [engine.md](engine.md)、形式は [golden.md](golden.md) |

`AXNode` は `{ role, name?, value?, properties?, children? }`。`role` は Chromium の内部ロール名(`RootWebArea`, `StaticText`, `heading` …)。無視されるノードは含めない。定義は `tests/support/a11y.ts`。

## プロトコルを足すとき

BiDi は `Engine` の上の 1 つのアダプタにすぎない。別のプロトコル(MCP: #178)や、プロトコルなしのインプロセス API(C ABI / JNI: #33)は、`kasumi-bidi` と同じ階層にクレートを足す(どちらも未実装)。エンジンは変えない。アダプタ同士は依存しない(MCP のアダプタを BiDi の上に載せない)。

テストは BiDi 経由で書くので、BiDi はなくならない前提でよい。

## 外部クレート

外部クレートは次の 2 つだけで、どちらもこの文書の層にある。`kasumi-engine` より下には入れない(経緯は #2。土台ごとの方針は [engine.md](engine.md) の「自作するものと借りるもの」)。

| クレート | 使う場所 | 扱い |
| --- | --- | --- |
| `serde_json` | `kasumi-bidi`(BiDi の JSON) | 残す。#35 でバイナリサイズを測り、増分が目立つようなら再検討する |
| `tungstenite` | `kasumi`(BiDi の WebSocket サーバー) | #50(ページのスクリプトから使う WebSocket)で自作に置き換える。フレーム処理は #50 でどのみち自作するので、サーバー側もそれを使い回す。それまでは残す |

外部クレートを足したくなったら、release バイナリの増分を添えて `needs-human` の issue にする。

## あるべき形と現状の差

| あるべき形 | 現状 |
| --- | --- |
| エージェント向けの機能(スナップショット、ref での操作、落ち着くまで待つ)はエンジンにあり、アダプタは呼ぶだけ | スナップショットはある(`kasumi:agent.snapshot`)。ref での操作と待つことは未実装(#176、#177) |
| 要素を探す手順はエンジンにある | `css` と `innerText` のロケータの手順が BiDi 層の `script.js` にある(#200) |
| 待つのはエンジン。アダプタのスレッドは止まらない | `pause` の `duration` を `Session` のスレッドが待つ(#201) |
| `network.*` のイベントを仕様どおりに送る | 未実装(#53) |
| BiDi のほかに、MCP とインプロセス API のアダプタが同じ階層に並ぶ | BiDi だけ(#178、#33) |
| user context ごとに cookie とストレージが分かれ、`userContext` で選べる | `"default"` だけ(#157) |
| WebSocket は自作(サーバーとページ用で共用) | サーバーは `tungstenite`(#50) |
