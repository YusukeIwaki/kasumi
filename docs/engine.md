# エンジンのアーキテクチャ(`kasumi-engine` の中)

`kasumi_engine::Engine` より下の話。クライアントから `Engine` に届くまでは [protocol.md](protocol.md)。

- 読者は、Puppeteer や WebDriver BiDi を十分に知っている人を想定する。ブラウザがふつうにすること(パースして DOM を作る、カスケードする、など)は説明しない。書くのは、kasumi がどう作ってあるか、何を省いたか、Chromium や仕様とどこが違うか。
- 何に対応しているかは [features.md](features.md)、Chromium の a11y ツリーの規則は [chromium-a11y.md](chromium-a11y.md)。
- **あるべき形を書く。** 今の実装がそれと違うところは「未実装」と書き、最後の「あるべき形と現状の差」にまとめる。実装を変えたら、同じコミットでこの文書を直す([AGENTS.md](../AGENTS.md))。

## 言葉

ブラウザと自動化ツールで通じる名前を、そのままの意味で使う。同じものを別の名前で呼ばない。コードの型名もこれに合わせる(合っていないものは右の列)。

| 言葉 | 意味 | 対応 | コード |
| --- | --- | --- | --- |
| ブラウザ | 1 つの `Engine`。プロセスに 1 つ | Puppeteer の `Browser` | `Engine`(ハンドル)、`runtime::Runtime`(本体) |
| user context | cookie とストレージの入れ物 | Puppeteer の `BrowserContext` | 未実装(#157)。`default` 1 つで、型は無い |
| BrowsingContext | Document を見せる場所。セッション履歴を持つ | BiDi の `browsingContext` | `runtime::BrowsingContext`。読み込む前の iframe のものは、`window` と `js`(realm)が `None` |
| トップレベルの BrowsingContext | 親の無い BrowsingContext。タブ | Puppeteer の `Page` | `ContextInfo::parent` が `None`。`js::Window::top_context` はその id |
| 子の BrowsingContext | iframe の中身 | Puppeteer の `Frame` | 同上 |
| Document | DOM の Document | | `dom::Document` |
| Window | 1 つの Document と、そのグローバルオブジェクト、それに付く状態(フォーカス、スクロール位置、タイマー、算出したスタイルなど) | | `js::Window`(Puppeteer の `Page` とは別物) |
| realm | Window のグローバルオブジェクトとその組み込み。Document が替わるたびに新しくなる | BiDi の window realm | `kasumi_js::Context`。番号は `ContextInfo::realm` |
| ナビゲーション | BrowsingContext の Document を替えること(またはフラグメントへの移動) | BiDi の `navigation` | `runtime::Navigation` |
| セッション履歴 | BrowsingContext ごとのエントリーの列 | | `runtime::History` |
| ビューポート | 1280x1024、デバイスピクセル比 1。Document の上を動く窓 | | `VIEWPORT`、位置は `Window::scroll` |
| ページのスクリプト | サイトが書いたスクリプト。プレリュードやヘルパーと区別して言う | | |

kasumi だけの言葉:

| 言葉 | 意味 |
| --- | --- |
| エンジンスレッド | すべての BrowsingContext を持ち、イベントループを回すスレッド |
| プレリュード | Web API を実装する JavaScript(`js/prelude.js`)。realm ごとに、ページのスクリプトより先に評価する |
| ホスト関数 / ホスト操作 | プレリュードが Rust を呼ぶ 1 つの関数と、その操作名(`host("setAttribute", …)`) |
| ヘルパー | アダプタが realm に持ち込む関数(`Engine::call_helper`)。ページのスクリプトからは見えない |
| 注目 | その Window を対象にした要求が最近あったこと。Chromium の「前面のタブ」に当たる |

## 持ち物の関係

```
Engine (ブラウザ)
└─ user context                      cookie の Jar、localStorage
   └─ BrowsingContext (トップレベル)   セッション履歴、sessionStorage、ポインタとキーの状態、進行中のナビゲーション
      ├─ Window                      今の Document と realm。ナビゲーションで丸ごと入れ替わる
      └─ 子の BrowsingContext (iframe) 同じ形。読み込むまでは id と親の要素だけ
```

- Window は覚えておかない(bfcache は無い)。BrowsingContext が持つ Window は常に 1 つ。
- user context は未実装で、`Jar` と `WebStorage` は `Runtime` に 1 つずつある(#157)。

## 層とモジュール

```
┌────────────────┐
│ kasumi-engine  │ ブラウザ本体。プロトコルを知らない
├───────┬────────┤
│ -js   │ -tls   │ OS やライブラリの安全なラッパー。unsafe はここだけ
└───────┴────────┘
```

| クレート | 責務 | 持ち込まないもの |
| --- | --- | --- |
| `kasumi-engine` | `Engine`(操作)と `Event`(通知)。ナビゲーション、DOM、スタイル、レイアウト、a11y、描画 | JSON、BiDi の用語、JSC の型 |
| `kasumi-js` | `Context::evaluate` とホスト関数の登録。JSC の C API を直接叩く | DOM や Web API の知識 |
| `kasumi-tls` | 接続(開く・読む・書く・閉じる)、TLS、エンジンスレッドが眠る場所(`Reactor`)、乱数。OS のシステムコールと OS の TLS 実装を直接叩く | HTTP の知識 |

エンジンの中は層にしない。`kasumi-engine/src/` のモジュールは仕事ごとに分かれていて、イベントループがそれらを呼ぶ。クレートに分けるのは、ビルド時間や組み込みの都合で必要になってから。

| モジュール | 仕事 |
| --- | --- |
| `runtime` | エンジンスレッドのイベントループ。BrowsingContext の表、要求の振り分け、タイマーと注目 |
| `navigation` | ナビゲーションの進行(要求、commit、パース、`DOMContentLoaded`、`load`)。リンクとフォームの行き先 |
| `history` | セッション履歴と、その中の移動 |
| `loader` | 要求の発行(`Asker`、`dispatch`)、リダイレクト、応答の受け取りと振り分け。スクリプト、スタイルシート、`fetch` |
| `frames` | iframe: 子の BrowsingContext の割り当て、読み込み、破棄 |
| `workers` | ワーカーの realm とメッセージ |
| `net` | URL、HTTP クライアント、cookie、CORS の判定、サイトの判定、応答の符号化、文字コードの判定 |
| `inflate` | DEFLATE の展開 |
| `html` | トークナイザ、ツリー構築、直列化 |
| `dom` | アリーナ上のノード木 |
| `css` / `style` | パーサ、セレクタ、メディアクエリ / カスケード |
| `a11y` | a11y ツリー |
| `snapshot` | エージェント向けスナップショット(ref つき) |
| `js` | `Window` と、プレリュードから呼ばれるホスト操作。フォームの送信、履歴の見え方、Web Storage |
| `layout` / `paint` | レイアウト、ヒットテスト / 描画と PNG |

`navigation` から `workers` までは `Runtime` のメソッドを仕事ごとに分けたもので、どれも同じ `Runtime` と `BrowsingContext` を直接読み書きする。あいだに層は無い(trait や中間の型を挟まない)。

## エンジンスレッドとイベントループ

目標は、1 つのセッションで 300 の BrowsingContext を並列に動かすこと。そのために決めてあること(#4):

- **エンジンスレッドは複数にできる形にする。** BrowsingContext はどれか 1 本のエンジンスレッドに属し、そのスレッドがイベントループ、DOM、スクリプトを持つ。スレッドをまたぐ共有状態は持たない。`Engine` はそのスレッドへのチャネルを包んだハンドル(`Clone + Send`)。未実装: 今は 1 本だけ(#52)。
- **エンジンスレッドは止まらない。** 1 周は「届いている要求を処理 → MessagePort の配送 → タイマー → Window が残した用事(リンクとフォーム、`fetch`、`IntersectionObserver` と `ResizeObserver`、`storage` イベント、ヘルパーの答え)→ 眠る → 届いた応答を処理」。眠るのは `kasumi-tls` の `Reactor::wait` で、要求、通信の進展、いちばん早いタイマーの期限のどれかで起きる。配送できるメッセージがあれば待ち時間を 0 にする。通信を待つ処理は、要求を出してループに戻り、応答が届いたときに続きを進める。
- **Window はイベントループに用事を残す。** ホスト操作の中からはナビゲーションも通信も始めない。行き先や要求を Window に書き残し(`Window::follow`、`requests`、`moves` など)、ループが次に拾う。スクリプトの実行中に Window を借りないための決まりでもある。
- **時間は実時間で進める。** タイマーを先送りする仮想時計は使わない。ポーリングするページが、待ち時間なしでサーバーを叩き続けることになるため。
- **スタイルが要る要求は、スタイルシートが届くまで保留する**(a11y ツリー、スナップショット、スクリーンショット。`Runtime::parked`)。エンジンスレッドは止めない。

### 注目していない Window のタイマーは間引く(#69)

「エージェントは一度にいくつもの Document には集中しない」ことを使う。ブラウザがバックグラウンドのタブにしていることと同じで、数字は Chromium の実測に合わせてある(裏のタブでは、`setInterval(…, 10)` も `setTimeout(0)` の連鎖も 1 秒に 1 回、`requestAnimationFrame` は 0 回、間引きは裏に回った瞬間から始まる)。

- **注目**: その BrowsingContext を対象にした要求が来てから 10 秒間(`KASUMI_ATTENTION_MS` で変えられる)。読み込み中と、`load` から 10 秒間も注目中として扱う(読み込み直後の初期化を遅らせないため)。親と iframe のあいだでは、最後に要求の対象になったものだけが注目中になる。
- **注目していない Window**: タイマーは、期限の次の「全 Window 共通の 1 秒の刻み」まで待たされる(`timer_due`)。刻みを揃えるので、Window がいくつあってもエンジンスレッドが起きるのは 1 秒に 1 回で済む。`requestAnimationFrame` のコールバックは保留のまま、注目が戻ると再開する。
- **間引かないもの**: 通信の応答とイベント、`MessageChannel` のメッセージ。止めるのではなく間引くので、セッションの維持などは遅れるだけで止まらない。
- タイマーの間引きはページに伝えず、文書を離れるまでは `document.visibilityState` を `visible` に保つ。ページの振る舞い(と a11y ツリー)を変えないため。
- [タイマーの間引きによる CPU 使用率の変化](profiling_notes.md#タイマー)

## realm とメモリ

- **スレッド内では JavaScriptCore の VM を共有する。** 同じスレッドの realm が 1 つの VM(ヒープ、コンパイル済みコード、GC。JSC の context group)を共有し、グローバルオブジェクトだけを別にする。realm 同士は、エンジンが渡さない限り互いのオブジェクトを見られない(渡すのは、同じオリジンの親と iframe の間だけ。「iframe」)。
  - realm で初めて実行する関数は、その realm 用のコードブロックを持つ。プレリュードの起動時に動かすコードは少なく保つ。[メモリの内訳と遅延生成の効果](profiling_notes.md#realm)
- **多くの Document が使わない部分は、最初に使われたときに作る**(#76)。呼ばれない関数の中で定義したものは、呼ばれるまで存在しない。

  | 部分 | 作られるとき |
  | --- | --- |
  | `location` | スクリプトが読んだとき、URL を反映する属性(`a.href` など)を読んだとき |
  | ユーザーの操作(フォーカス、クリックの既定動作、ポインタとキーボード、テキストの編集、Tab の移動) | 最初の入力、`click()`、`focus()` / `blur()`、テキストの選択範囲の API |
  | フォームのコントロールのインターフェース(5 つ) | その要素のラッパーを最初に作ったとき、スクリプトが名前を読んだとき |
  | `dialog` の開閉(`HTMLDialogElement`、モーダルの積み重ね) | 同上、または `method="dialog"` のフォームが送信されたとき |
  | 表のインターフェース(4 つ) | 同上 |
  | プロパティを持つ要素のインターフェース(`a`、`img` など 7 つ) | 同上 |
  | プロパティを持たない要素のインターフェース(`div` など 14 個) | 同上 |

  - グローバルの名前(`HTMLAnchorElement` など)は、読まれたときにインターフェースを作って自分を普通のプロパティに置き換えるアクセサ。読む前に `Object.getOwnPropertyDescriptor(window, "HTMLAnchorElement")` を見るとアクセサに見える点だけが Chromium と違う。
  - `fetch` まわり(`Headers` / `Request` / `Response` / `Blob` / `FormData` / `TextEncoder` など)、`Storage`、`crypto` も同じく最初に使われたときに作る。
- **全 realm が評価するスクリプト(プレリュード、アダプタのヘルパー)は、スレッドごとに 1 回だけパースして共有する**(`kasumi-js` の `evaluate_shared`、JavaScriptCore の `JSScript`)。`JSEvaluateScript` は評価のたびにソースの文字列を複製し、realm がそれを持ち続ける。
- Fetch、ストリーム、XHR などはグローバルの入口だけをプレリュードに置く。いずれかが最初に使われると、ホスト操作 `fetchFactory` が `js/fetch.js` の関数を返す。コンパイル済みのスクリプトはスレッドで共有し、評価と API の生成は realm ごとに行う。プレリュードが保持するイベントなどの実装を引数で渡すので、ページが同名のグローバルを上書きしていても影響を受けない。
- **解放した realm は、まとめて回収する。** JSC のタイマー駆動の GC はランループが無いと動かないので、解放した realm の数が生きている数の 1/4 を超えたら同期的に回収する(`kasumi-js` の `Drop`)。

[300 個の BrowsingContext を開いたときのメモリと処理時間](profiling_notes.md#複数タブ)

## ナビゲーション

`Navigation` が段階を持ち、応答が届くたびに `advance` で進めるところまで進む。

1. **Document を要求した。** 応答が届くまで、BrowsingContext は前の Window を見せ続ける。届いたら新しい Window(新しい Document と realm)に切り替える(commit)。
2. **パース中。** `<script src>` に当たると取得を始め、届くまでパーサだけが止まる(`defer` / `async` は止めずに取得だけ始める)。止まっている間も、そこまでの DOM は Window にあり、タイマーや `script.evaluate` から見える。
3. **パース完了。** `defer` のスクリプトが全部届いたら文書順に実行し、`DOMContentLoaded`。
4. **`DOMContentLoaded` 済み。** スタイルシート(`<link>` と `@import`)と、届いた順に実行するスクリプトが全部届いたら `load`。

- スタイルシートは、パーサが止まるたび・終わったときと、スタイルを使う要求が来たときに、Document から探して未取得のものを要求する。画像は読み込まない。
- **スタイルシートの `link`** は、文書の更新後に `Runtime::start_sheets` が接続済みの要素を調べる。パーサ、`innerHTML`、フラグメントのいずれでも、前回と URL または用途が変わったものを読み込む。`preload as="style"` から `stylesheet` に変えたときは応答を再利用し、改めて `load` を送る。失敗時は `error`。待っている間に外れた要素や古い URL への通知は捨てる。
- **`meta` の自動更新** は Window の `load` のあと、最初の有効な `refresh` をタイマーに登録する。URL が無ければ再読み込みする。
- **`async` のスクリプトと、スクリプトが挿入した外部スクリプト**は、パーサを止めずに取得し、届いた順に実行する(`Window::inserted_scripts` → `Runtime::start_scripts`)。実行のあとその要素に `load`、取得できなければ `error` を送る。アドレスは準備した時点(挿入したとき、または挿入済みの要素に `src` を付けたとき)のものを使う。`DOMContentLoaded` はこれらを待たず、`load` は待つ。Window が入れ替わったあとに届いたものは捨てる(realm の番号で見分ける)。`type="module"` は未対応(#20)。
- 進行中のナビゲーションがある BrowsingContext で新しいナビゲーションを始めると、前のものは中止になる(`NavigationAborted`)。
- 取得が 30 秒進まなければ失敗にする。
- URL は WHATWG URL のパーサ(`net/url.rs`)で読む。期待値は `bun tools/url-capture.ts` で Chromium から採取する。本文は UTF-8 の HTML として解釈する(「自作するものと借りるもの」の文字コードの項)。
- `Error.stack` に位置が出るように、外部スクリプトはリダイレクト後の URL と先頭行、インラインは Document の URL と開始タグの末尾の行を JavaScriptCore に渡す。スタックの表示形式は JavaScriptCore に従い、URL のクエリが省略されることがある。

### リダイレクト

HTTP のリダイレクト(301 / 302 / 303 / 307 / 308 で `Location` があるもの)は、応答を受け取る 1 か所(`redirected`)で追う。Document、スクリプト、スタイルシートは 20 回まで追い、それを超えるか、行き先が http(s) でなければ失敗にする。`Location` にフラグメントが無ければ、もとの URL のフラグメントを引き継ぐ。ナビゲーションの結果の URL と、以後の `Load` などのイベントの URL は行き着いた先になる(`NavigationStarted` だけは頼まれた URL)。`fetch` のリダイレクトは、CORS の規則があるので `net/fetch.rs` の `follow` が決める。

### セッション履歴

`History` はエントリーの列(URL、`pushState` の状態、どの Document のものか)と現在位置。最初のエントリーは、BrowsingContext を作ったときの `about:blank`。**戻る・進む・再読み込みは、そのエントリーの URL を GET で取り直す**(#27 の決定。軽さを優先)。

- Document を替えるナビゲーション(`Engine::navigate`、リンク、form、`location` への代入)は、commit のときにエントリーを足す。`location.replace`、今と同じ URL へのナビゲーション、`load` より前にスクリプトが始めたナビゲーションは、足さずに今のエントリーを置き換える(Chromium と同じ)。
- Document を替えない変化は、スクリプトから見てその場で起きる: フラグメントだけのナビゲーションと `history.pushState` / `replaceState` は、ホスト操作の中で Window の URL と履歴の見え方(`js/history.rs` の `HistoryView`)を書き換え、何をしたか(`Move`)を残す。イベントループがそれを拾って `History` に反映し、`Event` を出す(`follow_links`)。
- `history.back()` / `forward()` / `go()` と `Engine::traverse_history` は、行き先が同じ Document のエントリーなら Window をそのままにして `popstate`(フラグメントだけが違えば続けて `hashchange`)を起こし、別の Document なら取り直す。取り直した Document には、そのエントリーの状態が `history.state` として戻る。
- `pushState` の状態は Window より長生きするので、文字列にして持つ(プレリュードの `serializeState`)。JSON で書けるものに加えて `undefined`、`NaN` など、`Date`、`Map`、`Set`、`BigInt` は元どおりに戻る。循環は `DataCloneError`、それ以外のクラスのオブジェクトはただのオブジェクトになる。
- スクリプトから見える `URL` クラスは、パースと直列化を `net/url.rs` に任せる(ホスト操作 `url`)。JS 側が持つのは直列化した文字列だけで、各部分は読まれたときにそこから切り出し、設定されたときは組み立て直してもう一度パーサに通す(通らなければ何も変えない)。`searchParams` は初めて読まれたときに作り、URL と互いに更新し合う。期待値は `tests/bidi/url.cases.ts` の `SCRIPT` を Chromium で採ったもの。Chromium に合わせて標準と違えてある点: `search = "?"` は `?` を残さない、special でないスキームから special なスキームへは変えられる。パーサが受けないもの(IPv6、非 ASCII のホスト、`file:`)は `new URL` でも `TypeError` になる。
- `a` と `area` の URL を分解するプロパティ(`protocol`、`host`、`pathname` など。HTML の HTMLHyperlinkElementUtils)は、読み書きのたびに `href` 属性を文書の URL に対して `URL` にし、その部分を返す・設定する。要素の側に URL を持たない。属性が無いか解析できないときは空文字列(`protocol` は `":"`)で、設定しても何も変わらない。設定すると `href` 属性は URL 全体の直列化になる(部分が拒まれて値が変わらなくても。ただし `host` / `hostname` が値のせいで拒まれたときは属性を書かない。Chromium がそうする)。期待値は同じ `SCRIPT` にある。

正しさは Chromium との一致で確かめる: `fixtures/nav-history` で `tests/bidi/history.cases.ts` の手順を両方で踏み、手順ごとに URL、`history.length`、`history.state`、Document に届いたイベント、BiDi のイベントを比べる(記録は `bun tools/history-capture.ts`。Chromium の側は、比べられるように bfcache を切って採る)。

- 仕様と違って Chromium に合わせた点: フラグメントだけのナビゲーションでも `popstate` が(`hashchange` より先に)起きる。`pushState` の URL が空文字列なら URL を変えない。`hashchange` は、フラグメント以外が同じ URL の間を動いたときだけ起きる。
- Chromium と違う点: POST で届いた Document に戻るときも GET で取り直す(Chromium は再送信を確かめる)。`load` より前のナビゲーションは、ユーザーのクリックによるものでもエントリーを置き換える(Chromium はスクリプトが始めたものだけ)。
- 別の Document を開くときは要求の前に `beforeunload` を送る。入れ替えが決まったときに古い Window に `pagehide` を送り、Document を `hidden` にして `visibilitychange` を送る。新しい Window では `load` のあとに `pageshow` を送る。Document を取り直すので `PageTransitionEvent.persisted` は常に false。同じ Document の履歴移動ではこれらのイベントを送らない。
- `history.scrollRestoration` の設定とスクロール位置をエントリーごとに持つ。同じスクリプト内で `pushState` の直後にスクロールしても元の位置を失わないよう、移動時点の位置を `Move` に含める。戻る・進むとき、行き先の設定が `auto` ならその位置を復元する。別の Document に戻った場合も読み込んだあとに復元する。
- 未対応: `beforeunload` の確認ダイアログ、`unload`、Navigation API(`window.navigation`)、iframe の中のナビゲーションを親の履歴に入れること(iframe は自分の履歴を持つ)。

### form の送信

フォームの検証は `js/form.rs` の `validity` を Web API、CSS の擬似クラス、a11y ツリーで共有する。空の必須テキスト欄は、検証では不正でも入力前の a11y ツリーでは不正と表示しない。`setCustomValidity` のメッセージは Document 内で要素ごとに保持し、空文字列で解除する。

クリックや `requestSubmit` での送信は、`novalidate` / `formnovalidate` が無い限り、送信前に対象の部品を文書順に検証する。不正な部品ごとにバブルしない `invalid` を送り、1 つでも不正なら送信しない。`invalid` をキャンセルするとその部品へのフォーカス移動を抑える。`checkValidity` はフォーカスを動かさない。`form.submit()` は検証も `submit` イベントも通らない。

`submit` イベントがキャンセルされなければ、エンジンがフォームを送ってナビゲーションする(`js/form.rs`)。何を送るか(コントロールの選別、`select` や `textarea` の値、改行の CRLF 化)と、3 つの符号化(urlencoded / multipart / text/plain)、ボタンの `formaction` / `formmethod` / `formenctype` による上書きを行う。要求には、送信元の Document の `Origin`(POST のとき)と `Referer` が付く。リンクをたどるときも `Referer` が付く。POST のあとのリダイレクトは、307 / 308 だけがフォームを送り直し、それ以外は GET になる。

正しさは Chromium との一致で確かめる: `fixtures/nav-form` のフォームを両方で送信し、サーバーに届いた要求と行き着いた URL を比べる(`tests/bidi/form.cases.ts`、記録は `bun tools/form-capture.ts`)。

- 仕様と違って Chromium に合わせた点: ボタンの `formenctype` は `Content-Type` を決めるが、本文が text/plain の形になるのは form 自身の `enctype` も text/plain のときだけで、それ以外は urlencoded になる(multipart は別で、ボタンの指定どおり)。
- `method="dialog"` のフォームはエンジンに送らず、プレリュードが自分を含む `dialog` を閉じる(`sendForm`)。`returnValue` は押したボタンの `value` 属性で、属性が無ければ変えない。Chromium に合わせて、ボタンを介さない送信(`requestSubmit()` / `submit()`)では空文字列にする(仕様は変えないと言う)。
- 未対応: 検証結果の吹き出し、`target`(常に同じ BrowsingContext で開く。#154)、ファイル、画像ボタンのクリック位置(0 を送る)、Enter キーなどによる暗黙の送信の一部。

## iframe

iframe の中身は、**必要になるまで読み込まない**(#68 の決定)。親と iframe を同時に動かし続けることはしない。

- iframe は子の BrowsingContext になる。親の `load` のときと、`Engine::contexts` が呼ばれたときに、Document の中の `iframe` 要素を探して子の BrowsingContext を割り当てる(`find_frames`)。この時点では id と「親のどの要素か」を覚えるだけで、Window も realm も通信も無い(`BrowsingContext::window` と `js` が `None`、`ContextInfo::realm` も `None`)。`Runtime::context` はこういう BrowsingContext を返さないので、Document が要る処理は、先に読み込む(`wake`)か、無いものとして扱う。
- **その子の BrowsingContext を対象にした要求が初めて来たとき**に、`src`(または `srcdoc`)を読み込む(`wake`)。要求は読み込みが終わるまで保留され、`load`(または失敗)の後に答える。`navigate` だけは、元の中身を読み込まずにそのままナビゲーションする。
- 親の a11y ツリーには `Iframe` ノードだけが出る(名前は `title`)。中身は子の BrowsingContext のツリー。Chromium の `Accessibility.getFullAXTree` も同じ分け方をする。
- 親の `load` は iframe を待たない。iframe 要素の `load` イベントは発火しない。スクリーンショットでは、iframe の部分は大きさだけ確保して空白(`fixtures/iframe-basics` の `outer` の画像が `failing` のままなのはこのため)。
- iframe 要素が Document から消えるか、親が別の Document にナビゲーションすると、子の BrowsingContext は破棄される(`ContextDestroyed`)。スクリプトが後から足した iframe は、次に `contexts` が呼ばれたときに見つかる。
- 子の BrowsingContext の URL は、読み込む前から「読み込んだらそうなる URL」を返す(`about:srcdoc` を含む)。
- **同じオリジンの親と子は、互いのオブジェクトに直接触れる。** 同じスレッドの realm は 1 つの VM(ヒープ)を共有するので、グローバルオブジェクトをそのまま渡せる(`kasumi-js` の `Global`。ホスト関数の答えとしてだけ渡せる)。
  - `iframe.contentWindow` は子の realm のグローバルオブジェクト、`contentDocument` はその `document`。子の `parent` / `top` / `frameElement` は親のもの。親の持つ表(`Window::frame_globals`、別オリジンの子は `Window::opaque_frames`)と、子の持つ親の窓(`Window::embedder`)は、子の Document が替わるたび(`commit`)に `Runtime` が書き直す。別オリジンなら `contentWindow` は `null`、子の `parent` は自分自身(Chromium は `postMessage` だけが見える窓を返す。#159)。
  - 子の Document のノードは子の realm のクラスのインスタンス(`paragraph instanceof HTMLElement` は親では false)。ブラウザと同じ。
  - **親のスクリプトが `contentWindow` に触れたとき、その iframe がまだ読み込まれていなければ、その場で空の Document(`about:blank`、親と同じオリジン)と realm を作って渡す**(ホスト関数の中で作り、`Window::made_frames` に置く。イベントループの `adopt_frames` がそれを子の BrowsingContext にする)。`src` / `srcdoc` があれば、そこで読み込みも始める(#68 の段階 3)。読み込まれると Window は新しくなるので、読み込む前に取った `contentWindow` は古い Window を指したままになる(ブラウザは同じ `WindowProxy` を保つ。#159)。
  - Document に入っていない iframe の `contentWindow` は `null`。
- 未対応: Window 間の `postMessage`(#159)。親の座標でのクリックが iframe の中の要素に届くこと(子の BrowsingContext を対象に、子の Document の座標でクリックすることはできる)。子の Document は、iframe の大きさではなくビューポートの大きさでレイアウトされる。

[iframe の読み込み前後のメモリ使用量](profiling_notes.md#iframe)

## ネットワーク

- **ノンブロッキング I/O**(Linux と Android は epoll。macOS / iOS は Network.framework。「TLS と接続」)。WebSocket のように開いたままの接続が多数あっても、スレッドを占有しないため。HTTP/1.1 だけ。名前解決だけはブロッキングの API しか無いので、別スレッドで行う。
- HTTP プロキシはリクエストごとに URL の方式と除外先から選ぶ。接続を再利用するキーにはプロキシの宛先も含める。HTTP ではプロキシに絶対 URL を送り、HTTPS では接続先のホストとポートを指定して `CONNECT` する。トンネルが開いた後に元のホスト名で TLS を開始する。失敗しても直接接続に切り替えない。
- 接続は keep-alive で使い回し、1 ホスト(とポート)あたりの同時接続は Chromium と同じ 6 本。超えた分は順番を待つ。この上限は BrowsingContext ごとではなくエンジンスレッド全体で数える。
- **応答が 1 バイトも届かないうちに接続が切れた要求は、送り直すことがある。** 使い回した接続なら必ず送り直す(サーバーが keep-alive を閉じたのと行き違っただけ。RFC 9112 §9.3.1)。新しい接続では 1 回だけ、2 度送っても害が無いとき(要求を 1 バイトも送っていないか、GET / HEAD / OPTIONS / PUT / DELETE。RFC 9110 §9.2.2)に送り直す。Chromium は新しい接続では送り直さないが、kasumi は接続の確立(TLS のハンドシェイクを含む)もエンジンスレッドで進めるので、スクリプトが長く走るとその間ハンドシェイクが止まり、相手(特にプロキシ)が待ちきれずに切ることがある(#204 で実測: 16〜24 秒止まって切られた)。POST を送りきったあとに切れたときは送り直さず、失敗にする。
- **使い終わった接続は 5 分で閉じる**(`KASUMI_IDLE_CONNECTION_MS` で変えられる)。5 分は Chromium の実測: 290 秒後の要求は同じ接続に載り、310 秒後の要求は新しい接続になった。Chromium は次の要求のときにまとめて片付けるが、kasumi は時間が来たら自分で閉じる(多数の BrowsingContext が開いたままになる使い方で、接続を持ち続けないため)。
- **要求を出すのは 1 か所**(`dispatch`)。だれのための要求か(`Asker`: 頼んだ Document、トップレベルの Document のサイト、種類、cookie を伴うか)から、付ける `Cookie` と `Sec-Fetch-Site` / `-Mode` / `-Dest` / `-User` を決める。リダイレクトの先への要求も同じ場所を通り、応答(リダイレクトの応答も)の `Set-Cookie` は `receive` の入り口で取り込む。
- **応答は届いた分ずつ取れる。** HTTP クライアントの `stream`(`net/http.rs`)で出した要求は、ヘッダーがそろった時点で頭(`Part::Head`)が、以後は届いた分の本文(`Part::Body`。圧縮は解いてある)が `take_parts` で取れる。スクリプトの要求はすべてこれで出す。Document、スクリプト、スタイルシートは完了した応答で受け取る。
- **`KASUMI_RESOLVE`**(テスト用): `"*.test=127.0.0.1,name=address"` の形で、名前を別の名前やアドレスに接続させる。名前解決のないテスト環境のためのもので、TLS の証明書の照合も接続先の名前で行われる。
- HTTP キャッシュは無い(#125)。

### cookie

cookie は `net/cookie.rs` の `Jar` が持つ。user context の持ち物で、その中のすべての BrowsingContext が共有する。エンジンが動いている間だけのもので、保存はしない。

- 受け取るときの検査(`Domain` が要求のホストに合うか、Public Suffix でないか、`Secure` は安全な接続からか、`__Secure-` / `__Host-` の条件、`SameSite=None` は `Secure` が必須、大きさの上限、有効期限は長くても 400 日)と、送るときの選別(ホスト、パス、`Secure`、`HttpOnly`、`SameSite`)は RFC 6265bis と Chromium の実測による。
- `SameSite`: 属性の無い cookie は `Lax` として扱う。別サイトからのトップレベルのナビゲーションには `Lax` まで(GET のとき)、別サイトの Document が読み込むものや `fetch` には `None` だけが付く。`Engine::navigate` などユーザーが始めたナビゲーションは同一サイト扱い。Chromium の「Lax + POST」(属性の無い cookie は、作られて 2 分以内なら別サイトからの POST にも付く)も同じにしてある。
- `document.cookie` は、Window が `Jar` を共有して直接読み書きする(ホスト操作 `cookie` / `setCookie`)。`HttpOnly` の cookie は見えず、置き換えられない。
- 未対応: partitioned cookie(`Partitioned`)、cookie の個数の上限、サードパーティ cookie の制限(Chromium 159 の既定と同じく制限しない)、iframe の中の Document の細かい扱い(トップレベルとサイトが同じかどうかだけを見る)。

### Web Storage

`localStorage` と `sessionStorage` は `js/storage.rs` の `WebStorage` が持つ。`Jar` と同じく user context の持ち物で、エンジンが動いている間だけのもの。

- 領域の鍵は、`localStorage` がオリジン、`sessionStorage` が「トップレベルの BrowsingContext + オリジン」。トップレベルの BrowsingContext を閉じると、その `sessionStorage` を捨てる。
- `http:` / `https:` 以外の Document(`about:blank` など)は領域を持たず、`localStorage` を読むと `SecurityError`。
- 1 つの領域は、キーと値を合わせて UTF-16 で 5M 単位まで。超える `setItem` は `QuotaExceededError`。
- `Storage` の形(名前付きプロパティを含む)はプレリュードが `Proxy` で作る。キーの並びは入れた順(Chromium はハッシュ順で、仕様は順序を決めていない)。
- 変更は `WebStorage::changes` に溜まり、イベントループ(`broadcast_storage`)が、同じ領域を見ているほかの Window に `storage` イベントを届ける。変えた Window 自身には届かない。

### サイトの判定と Public Suffix List

`app.example.co.uk` と `api.example.co.uk` が同じサイトかどうか、`Domain=co.uk` を拒否すべきかどうかは、Public Suffix List で決まる(`net/site.rs`)。#83 の決定で、リストを変換した表を自作のデータとしてバイナリに持つ。

- 表は `crates/kasumi-engine/src/net/public_suffix_list.deflate`。リストの規則(ICANN とプライベートの両方。Chromium と同じ)を ASCII にして並べ、DEFLATE で圧縮したもの(約 48 KB)。初めて使うときに自作の inflate で展開し(約 150 KB)、行の二分探索で引く。
- 作り直すのは `bun tools/psl-update.ts`(テストではないので外部に取りに行く)。手で編集しない。表は Mozilla Public License 2.0(`public_suffix_list.md`)。
- `Sec-Fetch-*` は、Chromium と同じく信頼できる宛先(https と、このマシン)にだけ送る。`Sec-Fetch-Site` はリダイレクトの経路全体で最も遠い関係を言う。`Sec-Fetch-User` はマウスやキーボードの操作が始めたナビゲーションと、`Engine::navigate` によるナビゲーションに付く。

正しさは Chromium との一致で確かめる: `fixtures/cookie-session` のサーバーを TLS ありとなしで立て、`tests/bidi/cookie.cases.ts` の手順を両方で踏んで、サーバーに届いた要求(`Cookie` と `Sec-Fetch-*`)、`document.cookie`、最後に残った cookie を比べる(記録は `bun tools/cookie-capture.ts`)。`*.example.test` や `*.co.uk` の名前は、kasumi では `KASUMI_RESOLVE`、Chromium では `--host-resolver-rules` でこのマシンに向ける。

### fetch と CORS

スクリプトの `fetch` は 2 つに分かれている。

- スクリプトから見える部分(`Headers` / `Request` / `Response` / `AbortController`)はプレリュード。
- **送ってよいか、応答をどこまで読ませてよいかの判定は `net/fetch.rs`(Rust)。** 同一オリジンポリシーと CORS が縛る相手はページ自身なので、ページのスクリプトが触れる側には置かない。プレリュード側の検査は、Chromium と同じ例外を投げるためのもの。

流れ: スクリプトが `fetch` を呼ぶと要求が Window に積まれ、イベントループ(`start_requests`)が拾う。別オリジンで、単純でないメソッドやヘッダーを含むときは、先に `OPTIONS`(preflight)を送り、許可されたら本番の要求を送る。許可は `Access-Control-Max-Age`(既定 5 秒、上限 2 時間)のあいだ覚える。頭が届いたところで CORS の判定とリダイレクトの追従をして `fetch` の Promise を解決する(`part` → `__kasumi.fetched`)。本文は `__kasumi.fetchedBody` / `fetchedEnd` で後から届き、プレリュードの `Source` にたまる。`text()` などは全部届くのを待ち、`Response.body`(`ReadableStream`)は届いた分から読める。頭が届いたあとの応答には時間切れが無い(SSE のように開いたままの応答のため)。失敗の理由はスクリプトには伝えず(`TypeError: Failed to fetch`)、標準エラーに `kasumi: warning: …` として出す。

正しさは Chromium との一致で確かめる: `tests/bidi/fetch.cases.ts` のスクリプトを両方で走らせ、スクリプトが見た結果と、サーバーに届いた要求(メソッド、`Origin`、`Referer`、`Access-Control-Request-*` など)を比べる。Chromium 側の記録は `bun tools/fetch-capture.ts` が `fetch.chromium.json` に書く。

- 仕様と違って Chromium に合わせた点: `Access-Control-Allow-Headers: *` は `Authorization` も許す。
- リダイレクトは追う(301 / 302 / 303 / 307 / 308、20 回まで)。メソッドの書き換え、別オリジンをまたいだときの `Origin: null`、`Authorization` の除去、`redirect: "error"` / `"manual"` は Chromium と一致を確認済み。
- `credentials` は cookie を送るか・受け取るかを決める。
- 本文はバイト列として扱う。スクリプトとエンジンの間は「バイナリ文字列」(1 文字が 1 バイト)で受け渡し、プレリュードの中でも本文はその形で持つ(ホスト操作の引数と戻り値はプリミティブだけ、という決まりのまま)。UTF-8 との変換はホスト操作 `utf8Encode` / `utf8Decode`。
- `arrayBuffer()` / `bytes()` / `blob()` / `formData()`、本文としての `ArrayBuffer`・型付き配列・`Blob`・`FormData`、`TextEncoder` / `TextDecoder`、`Blob` / `File`、`FormData`(form 要素からも作れる。ファイルは含まれない)がある(`makeFetch`)。
- `TextDecoder` が受け付けるのは UTF-8 だけ(#42 の決定のとおり。Chromium は Shift_JIS なども受け付ける)。
- `ReadableStream` は既定のリーダー、`tee()`、`for await`、`pipeTo`、`pipeThrough` に対応。`WritableStream` は書き込みの完了を順に待ち、処理中の分も含めて `desiredSize` を計算する。`pipeTo` は両端をロックして運び、失敗や `AbortSignal` による中断を相手側に伝えてロックを解放する。
- `TransformStream` は読み手の要求に応じて次の書き込みを進める。`TextEncoderStream` と `TextDecoderStream` はその上で UTF-8 を変換する。分割されたサロゲートペアと UTF-8 の途中のバイトは次の入力まで保持する。
- `EventSource` は `fetch` で受け取った `text/event-stream` を届いた分から読む。本文を複製する必要がないため読み終えたバイトは捨てる。空行でイベントを区切り、複数の `data` を改行でつなぐ。切断時は `retry` ミリ秒（既定は 3000）待ち、最後の ID を `Last-Event-ID` に入れて再接続する。`close()`、HTTP 204 などの 200 以外の応答、異なる MIME 型で終了する。
- `XMLHttpRequest` は `fetch` の上に作ってある(同じ要求、同じ CORS)。イベントの順序、`responseType`(`text` / `json` / `arraybuffer` / `blob`)、`timeout`、`abort()`、`upload`、届いた分だけの `responseText` は Chromium と比べてある。
- Chromium と違う点: 同期の `XMLHttpRequest`(`open` の第 3 引数が `false`)は `NotSupportedError`(エンジンスレッドは待たない)。本文がストリームの要求は、全部書かれるのを待ってから送る(Chromium は HTTP/2 でなければ失敗させる)。`upload` のイベントは送り始めた時点でまとめて起こす。`upload` にリスナーがあっても preflight を強制しない。
- 未対応: BYOB リーダー、圧縮・展開のストリーム、`responseXML` と `responseType = "document"`。

### 圧縮の展開

- `Accept-Encoding` で名乗るのは `gzip, deflate` だけ。サーバーは名乗った方式からしか選ばないので、Brotli と zstd の応答は来ない。Chromium は `gzip, deflate, br, zstd` を名乗るので、リクエストヘッダーには差がある。困るサイトが出たら Brotli を足す(固定辞書が約 120KB ある)。
- 展開(inflate)は自作する。OS と連携する利点が無く、FFI を増やさずに済むため。PNG のデコードでも同じ実装を使う。実装は `inflate.rs`(ネットワークに依存しない)。入力がどこで分割されて届いても続きから処理できる。
- gzip と zlib の包みを解くのは `net/coding.rs`。細かい挙動は Chromium で確かめたものに合わせてある: 途中で終わったストリームは展開できたところまでを使う(エラーにしない)、データの後ろのチェックサムは検証しない、`deflate` は zlib ヘッダーの有無どちらも受け付ける、知らない名前の符号化は本文をそのまま使う、壊れたデータはナビゲーションの失敗(Chromium の `ERR_CONTENT_DECODING_FAILED`)。
- 複数の符号化を重ねた応答は、指定と逆の順に展開する。`Content-Encoding: gzip, deflate` なら、受信のたびに deflate で展開した新しい部分だけを gzip に渡す。
- WebSocket の permessage-deflate は名乗らない。

## TLS と接続(`kasumi-tls`)

TLS は OS が提供する実装を使う。JavaScriptCore と同じく、同梱せずに借りる。

| 環境 | 使うもの | 接続を持つのは |
| --- | --- | --- |
| Linux | システムの OpenSSL(libssl) | kasumi(epoll) |
| macOS / iOS | Network.framework | OS(完了の通知だけを受け取る) |
| Android | Java の `SSLEngine` を JNI 経由で使う(NDK には TLS の C API が無い)。未実装 | kasumi(epoll) |

- macOS / iOS で Secure Transport を使わないのは、TLS 1.2 までしか対応せず、非推奨だから。Network.framework は TLS だけを切り出して使えず、TCP の接続ごと OS が持つ。
- そのため、エンジンから見えるインターフェースは「暗号化と復号」ではなく**接続**の単位にする: 開く、読む、書く、閉じる、そして「読めるようになった」「書けるようになった」「閉じた」の通知。平文の HTTP も同じインターフェースを通る。HTTP の状態機械はこの上に載り、OS の違いを知らない。
- 接続を運ぶ実装は 3 つ。Linux / Android 用の epoll(`epoll.rs`)、macOS / iOS 用の Network.framework(`network.rs`)、それ以外の OS 用の「接続ごとにスレッドを立ててブロッキングで読む」実装(`threads.rs`)。どれも形は同じ(エンジンスレッドは通知だけを受け取る)。どの OS でも `RUSTFLAGS="--cfg kasumi_threads"` でビルドすると `threads.rs` になり、CI は Linux でこちらのテストも走らせる。
- **TLS があるのは Linux(OpenSSL、`openssl.rs`)と macOS / iOS(Network.framework)。** それ以外の OS では `https:` のナビゲーションは失敗する(`no_tls.rs`)。
- OpenSSL にはソケットを渡さない。届いた暗号文を渡し、送る暗号文を受け取る(メモリ BIO)。接続を運ぶ実装(epoll でもスレッドでも)と独立なので、どちらの上でも同じに動く。Android の `SSLEngine` も同じ形に載る。
- Linux では HTTP クライアントが `CONNECT` の応答ヘッダーを読み、成功時に同じ接続で `Reactor::start_tls` を呼ぶ。macOS 14 / iOS 17 以降では Network.framework にプロキシを指定し、トンネルの確立も OS に任せる。古い OS では HTTPS のプロキシ経由の接続は失敗する。
- Network.framework では、TLS は接続の一部として OS が行う(`network.rs` の `SECURES`)。コールバックは接続の番号だけを持つブロックで受け、番号から接続を引く(閉じた接続のコールバックは何もしない)。ブロックは外部クレートを使わず、ABI どおりに手で組み立てている。
- macOS / iOS での証明書の検証は、OS が用意した信頼オブジェクトを自分で評価する(`SecTrustEvaluateWithError`)。既定の検証に任せると、拒否の理由が番号でしか分からないため。
- macOS では、エンジンスレッドは kqueue で眠る(起こす合図はユーザーイベント、期限は `NOTE_CRITICAL` のタイマー)。ふつうの待ち方だと、バックグラウンドのプロセスのタイマーを OS が数十ミリ秒遅らせる: CI では 10 ms の待ちが約 27 ms になり、ページの `setInterval` が 3 分の 1 の速さになった。
- macOS の CI(pull request のときだけ、Apple Silicon のランナーで走る)が HTTPS のテストを通している。ただし「OS が信頼する証明書を受け入れる」テストは Linux だけ: macOS の信頼はキーチェーンにあり、テストから足すにはシステムを書き換える必要があるため。
- `Engine::accept_insecure_certificates` はエンジン全体に効き、以後に開く接続から適用される。検証する接続としない接続は、使い回しのプールを分ける。
- 検証するときは、OS が信頼する発行元であることと、証明書が接続先の名前(または IP アドレス)のものであることの両方を確かめる。SNI にはホスト名だけを載せる(IP アドレスは載せない)。ALPN は送らない。
- サーバーが TLS の終了通知(close_notify)を送らずに接続を閉じても、エラーにせず本文の終わりとして扱う。ハンドシェイク中に閉じられたら失敗。
- 証明書の検証は OS の証明書ストアに従う。Linux では OpenSSL の既定の場所で、`SSL_CERT_FILE` / `SSL_CERT_DIR` で変えられる(テストはこれで自己署名の証明書を信頼させている)。
- クライアント証明書は、ファイルで渡す方法と、OS の証明書ストアにあるものを使う方法の両方を、同じ仕組みの上に載せられる(未実装)。
- OS ごとに対応する暗号やエラーの出方が違うので、テストは各 OS で走らせる必要がある。

## スクリプトと DOM

スクリプトから見える Web API(Node、Element、イベント、URL など)は、**JavaScript で書いたプレリュード**(`js/prelude.js`)が実装している。プレリュードはエンジンを 1 つのホスト関数だけで呼ぶ。引数は操作名とプリミティブ値で、ノードは数値の id として行き来する(`js/mod.rs` の `call`)。

```
ページのスクリプト ──▶ prelude.js (API の形、イベントの伝播、ラッパーの同一性)
                          │ host("setAttribute", 12, "class", "x")
                          ▼
                     js/mod.rs (DOM の読み書き、セレクタ照合、HTML のパースと直列化)
```

- FFI が 1 関数で済むので、`unsafe` は `kasumi-js` の中の小さな範囲に収まる。インターフェースごとに JSC のクラスを定義しない。
- API の形(プロパティ、既定値、例外の種類)は JS 側、木の整合性(循環の禁止など)は Rust 側が守る。
- ラッパーは id ごとに 1 つを `Map` で保持する。Window が生きている間は解放されない。
- 呼び出しごとに文字列の受け渡しがあるので速くはない。60fps を狙わない前提での選択。遅さが問題になったら、よく使う操作から専用の経路に置き換える。
- エンジンからスクリプトへの通知(`DOMContentLoaded`、`load`、`readyState`、入力、`fetch` の応答)は、プレリュードが公開する `__kasumi` を評価して行う。ホスト操作の中からスクリプトは評価できない。
- プレリュードは全 realm が起動時に評価するので、そこで作るものと動かすものが realm あたりのメモリになる(「realm とメモリ」)。使わない Document が多いものは、最初に使われたときに作る関数(`interfaceOf`、`user`)の中に置く。
- 期限が来たタイマーは、1 つずつ別々の呼び出しで実行する(`__kasumi.runTimers` が 1 つ実行して戻り、同時に期限が来ていたものが残っていればエンジンがすぐ呼び直す)。JavaScriptCore はいちばん外側の呼び出しが戻るときにマイクロタスクを流すので、タイマーとタイマーの間でマイクロタスクが走る。
- **`dialog`**(HTML §4.11.4)はプレリュードだけで持つ(最初に使われたときに作る `makeDialogs`)。開いているかどうかは `open` 属性、`returnValue` と「開く前にフォーカスがあった要素」はラッパーに、開いているモーダルの並び(最後がいちばん上)はプレリュードの配列にある。いちばん上が変わるたびにホスト操作 `modal` でエンジンに知らせる(a11y ツリーが見る)。
  - `show()` / `showModal()` は `beforetoggle`(取り消せる)のあと `open` を付け、フォーカスを中へ移す: `autofocus` のあるもの、無ければ最初のフォーカスできる表示中の要素、どちらも無ければ `dialog` 自身。`close()` は開く前の要素へフォーカスを戻す。閉じた `dialog` への `close()` / `requestClose()` は何もしない。
  - `toggle` と `close` はタスクで届く(タイマーと同じ待ち行列)。続けて開閉したときの `toggle` は 1 つにまとまり、`oldState` は最初の状態になる。**Chromium は `close` を次のフレームで、`toggle` をタスクで発火するので、2 つの順序は Chromium でも時機による。** kasumi は `toggle`、`close` の順(仕様の順)。
  - モーダルの `dialog` を文書から外すと、モーダルでなくなる(`open` 属性は残る)。木の変更の関数が呼ぶ `beforeRemoval` に、モーダルが開いている間だけ相乗りする。
  - Chromium と違う点: スクリプトが開いているモーダルの `open` 属性を外したら、外側を元に戻す(Chromium では未確認)。`cancel` を続けて取り消すことへの制限(close watcher)は無い。最前面の層、`:modal`、`closedby`、`commandfor` は未実装(#253)。
- **Window の名前付きアクセス**では、JavaScriptCore で空のクラスを使い、realm ごとにグローバルオブジェクト専用のプロトタイプを作る。そこにアクセサを置くので、同名のグローバル変数や Window 自身のプロパティが優先される。スクリプト実行前とパース終了時、名前に関わる DOM の変更時に、文書内の `id` と `embed` / `form` / `iframe` / `img` / `object` の `name` を同期する。参照時に文書順で検索し、複数あればライブな `HTMLCollection` を返す。`iframe` は子の Window を公開するまでは要素を返す(#159)。
- `MessageChannel` は同じ realm の 2 つの `MessagePort` をつなぐ。`postMessage` は呼び出し時にデータを複製する。受信側が `start()` を呼ぶか `onmessage` を設定するまでメッセージを保留する。配送待ちの有無を `Window::message_pending` に記録し、タイマーの期限とは独立に配送する。マイクロタスクが間に入れるように、イベントループの 1 周で realm ごとに 1 件ずつ送る。転送できるのは ArrayBuffer で、ポート自体の転送には対応しない。
- `requestIdleCallback` は最初の予約で Window ごとの待ち行列を作る。`runTimers` が期限の来たタイマーを処理した後、1 回に 1 件を呼び出す。空き時間の目安は次のタイマーまで、最長 50 ms。予約の期限を過ぎたものを優先し、その場合は `didTimeout` が真で残り時間は 0 になる。Chromium の描画スケジュールは再現しない。
- `reportError` は Window に `ErrorEvent` を同期的に送り、キャンセルされなければ標準エラーに出す。`window.onerror` にはメッセージ、URL、行、桁、元の値を渡す。このハンドラは真を返すと通知をキャンセルする。位置は JavaScriptCore のスタックから取るため、取得できない場合は空の URL と 0 を返す。
- **`Worker`(専用ワーカー)は、作った Document と同じエンジンスレッドの別 realm**(#140 の仮決め)。並列には動かない: ワーカーの長い計算は、ページのスクリプトと同じく、そのスレッドの他の realm を待たせる。
  - 持ち物: `Runtime::contexts` の中の、`worker` を持つ要素(`workers.rs` の `Worker`)。要求とタイマーの仕組みを BrowsingContext と共有するためにそこに置くだけで、BrowsingContext としては見せない(一覧にも `Event` にも出ない)。空の Document を持つが、スクリプトからは見えない。cookie と Web Storage の入れ物、トップレベルのサイトは作った Document と同じ。注目(タイマーの間引き)は作った Document に従う。
  - realm はプレリュードを評価したあと `__kasumi.becomeWorker` で Window のもの(`window`、`document`、DOM のインターフェース、`alert` など)を消し、`WorkerGlobalScope` のもの(`postMessage`、`close`、`name`、`WorkerNavigator`)を足す。JavaScriptCore ではグローバルオブジェクトのプロトタイプを替えられないので、`self instanceof WorkerGlobalScope` は `Symbol.hasInstance` で答える。
  - メッセージは履歴の state と同じ直列化でテキストにして渡す(`Window::workers`)。イベントループの `run_workers` が運び、届け先では 1 件が 1 つのタスクになる。スクリプトが届いて実行されるまでのメッセージは待たせる。テキストにするので、`ArrayBuffer` や `MessagePort` の転送はできない(#207)。
  - ワーカーの中で誰も処理しなかった例外は、作った側の `Worker` に `error`(`ErrorEvent`)として届く。スクリプトを取得できなければ、ただの `error` イベント。
  - 終わるとき: `terminate()`(届いていないメッセージは捨てる)、ワーカー自身の `close()`(その時点までに送ったメッセージは届ける)、作った Document が替わる・BrowsingContext が閉じる。ワーカーが作ったワーカーも一緒に終わる。
  - `importScripts` は、取得して実行し終えるまで戻らない API で、エンジンスレッドでは待てない。URL を渡すと `NetworkError` を投げる(#207)。
- スクリプト要素のコード、イベントリスナー、タイマーのコールバックが投げた例外は、その realm のグローバルオブジェクトに `error` イベント(`ErrorEvent`)として報告する(HTML §8.1.4.6)。スクリプト要素のものは `kasumi-js` の `evaluate_reporting` が、投げられた値をそのままプレリュードに渡す。誰も `preventDefault` しなければ標準エラーに出す。
- `structuredClone` は同じ realm 内で複製元と複製先を対応付け、循環参照や複数のビューが共有するバッファを保つ。対象は通常のオブジェクト、配列、Map、Set、Date、RegExp、Error、ArrayBuffer とそのビューなど。転送は ArrayBuffer に限り、複製が成功してから元のバッファを切り離す。JavaScriptCore に `ArrayBuffer.prototype.transfer` がない場合は転送を `DataCloneError` とする。
- `btoa` と `atob` は 1 文字が 1 バイトを表す文字列を扱う。`atob` は ASCII の空白を取り除き、末尾の `=` が省略された入力も受け付ける。
- `performance` は最初の参照時に作る。計測点と区間は realm ごとに保持し、同名の計測点が複数あれば `measure` は最後に記録したものを使う。`getEntriesByName` は開始時刻順に返す。時刻は `Date.now()` から realm の開始時刻を引いたミリ秒で、`navigationStart` を 0 とする。高精度の単調時計ではない。`detail` のコピーには履歴と同じ直列化を使うため、循環参照などに制限がある。
- `getModifierState` はイベントを作ったときの修飾キーの状態を返す。キーボードの操作で押した修飾キーはマウスとポインタのイベントにも渡す。`Accel` は Linux の Chromium に合わせて `Control` として扱う。
- `TreeWalker` と `NodeIterator` は最初の利用時にインターフェースを作る。移動のたびに現在の木をたどり、`whatToShow` とフィルターで対象を絞る。`FILTER_REJECT` で子孫まで除くのは `TreeWalker` だけ。`NodeIterator` はノードの削除前に参照位置を更新する。通知先は弱参照で持ち、走査を終えたオブジェクトを保持し続けない。
- `Range` / `Selection` は、プレリュードだけで持つ(最初に使われたときに作る `makeRanges`)。境界点はノードとオフセットの組で、木の順序は根からの添字の列を比べて決める。生きている範囲は `WeakRef` で覚えておき、木の変更の関数(`insert` / `detach` / `replaceAll` / `setData` と `innerHTML`)から、DOM §5.5 のとおりに境界点を動かす。1 つも作られていない文書では、この確認は `rangeApi` が `null` かどうかの 1 回だけ。パーサが足すノードは(`MutationObserver` と同じく)ここを通らない。選択は文書に 1 つで、範囲 1 つと向きを持ち、変わると `selectionchange` をタスクで 1 回送る。入力欄の中の選択(`selectionStart` など)とはまだ繋がっていない(#151)。範囲の箱(`getClientRects`)のために、レイアウトは単語の矩形に、どのテキストノードの単語かを覚えている(`Rect::text`。当たり判定に使う `area` はこれまでどおり親の要素)。テキストの一部だけが範囲に入るときは、そのテキストの行ごとの箱を文字数で按分する(字幅がすべて同じとみなす近似)。
- コレクション: プレリュードの中ではノードの列は配列(`childrenOf`、`elementsOf`、`queryAll`)。スクリプトには `NodeList` / `HTMLCollection` を渡す。添字と名前でのアクセスのために `Proxy` で、ライブなものは Document の改訂番号(`Document::revision`)が変わっていたら読み直す。`children` / `childNodes` などは、同じノードからは同じオブジェクトを返す。
- `getElementsByName` は HTML 要素の `name` を大文字小文字も含めて比較し、ライブな `NodeList` を返す。引数はセレクタに埋め込まない。
- `compareDocumentPosition` は両ノードから親をたどり、共通の祖先の子の順序を比べる。別々の木にあるノードの順序はそれぞれの根の id で決める。仕様上、この順序は実装に任されている。
- `classList` と `relList` は同じ `DOMTokenList` の実装を使う。最初の参照時に作り、読み出すたびに属性の値から重複を除いたトークンを得る。変更は `setAttribute` を通す。`relList.supports()` は Chromium で確認したリンク種別を要素ごとに判定する。`prefetch` などに対して真を返しても、リソースの先読みは行わない。
- 属性は修飾名(`xlink:href`)と値の組で持つ。名前空間を持つ属性(SVG の中にパーサが置いた `xlink:*` / `xml:*` / `xmlns`、スクリプトが `setAttributeNS` で置いたもの)だけ、`Element::attribute_namespaces` に修飾名ごとの名前空間を別に持つ。
- スクリプトによる DOM の変更は、プレリュードの `insert` / `detach` / `replaceAll` / `setData` と `setAttribute` / `removeAttribute` を必ず通す。`MutationObserver` への記録、スクリプトが挿入した `script` 要素の実行、`on*` 属性の反映がここに掛かっている。読み込み中に `childList` の監視が始まると、パーサの実行中だけ `Document` が追加時点の親、子、前後のきょうだいを記録する。次のスクリプトの実行前とパース終了時に `parserAdded` が記録を取り出し、スクリプトによる変更と同じ通知処理に渡す。
- Rust 側で DOM を変える経路は `Document` の `&mut self` メソッドだけにする(改訂番号がスタイルのキャッシュの鍵になり、同じ場所で変更を記録する。「DOM の変更とスタイルの部分計算」)。ノードの中身を `&mut` で外に渡すのは `element_mut` だけ。
- イベントハンドラ: `onclick="..."` などの属性は、最初に必要になったとき(そのイベントが届いたとき、プロパティが読まれたとき)にコンパイルする。スコープは要素 → フォーム → Document。`window.onload = fn` は、グローバルオブジェクトに定義しておかず、スクリプトが作った普通のプロパティをイベントの配送時に読む(グローバルオブジェクトのプロパティは realm ごとのメモリが大きいため)。そのため `"onload" in window` は、設定するまで false(Chromium は true)。要素の `on*` プロパティは、よく使われる 20 種類だけを持つ。
- `select` の選択状態は、`option` ごとに `Element::checked` に持つ(チェックボックスと同じ欄)。どれが選ばれているかは `Document::selected_options` が決め、a11y・フォームの送信・`:checked`・スクリプトが同じものを見る。
- `crypto`: 乱数は `kasumi-tls` 経由で OS から取得する。`getRandomValues` は整数型の配列に 1 回 65,536 バイトまで書き込み、`randomUUID` はバージョン 4 の UUID を返す。
- 入力欄の `pattern` は、解析後や入力値の変更時、検証時、a11y ツリーを作る前にスクリプトエンジンに評価させる(`__kasumi.syncPatterns` → `Document::pattern_mismatch`)。正規表現エンジンを Rust 側に持たないため(#84 の決定)。`pattern` を持つ入力欄が無ければ何もしない。

### レイアウトを聞く API

- レイアウトの結果は、`getBoundingClientRect`、`offset*`、`client*`、`getComputedStyle` から見える。呼ばれたときにレイアウトし、結果は Window が保持する(`Window::laid_out`)。Document が変わっても、箱の位置と寸法に効かない変更なら前の結果をそのまま使う(「DOM の変更とスタイルの部分計算」の「レイアウト」)。計算済みのスタイルとレイアウトが今の Document のものなら、スタイルシートを読み直さずにそれを使う。保持する結果の色は古いことがある(位置を聞く側は色を読まない。スクリーンショットは毎回レイアウトし直す)。
- スクリプトとオブザーバーは箱を要素 1 つずつ聞くので、1 回の答えが全矩形の走査にならないようにする。レイアウトの結果(`layout::DisplayList`)は、矩形の列と一緒に「ノード → そのノードの場所を表す矩形」の索引を持つ。索引は、箱を最初に聞かれたときに 1 度だけ作り、レイアウトの結果と一緒に捨てる(箱を聞かれない文書では作らない)。中身は、ノードごとの「自分か子孫の最初の矩形」と「そのうち空でない最初の矩形」(矩形を順に見て、まだ無い祖先にだけ伝える)、それにノードごとにまとめた矩形の番号。固定配置かどうか(`is_fixed`)、最初の箱(`first_area`)、ブロックの箱は索引を引くだけ。インライン要素の行ごとの箱(`boxes`)は、その要素の子孫をたどって矩形の番号を集め、列の順に並べ直してからまとめる(仕事はその要素の中身に比例する)。矩形の並び(描画順)は変えない。計測は [プロファイリングノート](profiling_notes.md#rect-index)
- インライン要素の矩形は、その要素(と子孫)の単語や箱の矩形を行ごとにまとめたもの(`DisplayList::boxes`)で、`getClientRects` は行ごとに 1 つ、`getBoundingClientRect` はその全体を返す。高さは文字の高さではなく行の高さ。
- `getComputedStyle` が返すのは、エンジンが算出しているプロパティだけ(それ以外は空文字列)で、`length` と添字で列挙できるのもそのプロパティ(プレリュードの `COMPUTED_PROPERTIES`。`style.rs` の `resolved` に足したらここにも足す)。
- `getBoundingClientRect` と `getClientRects` はビューポートからの位置、`offsetTop` などは Document の中の位置。
- `IntersectionObserver`(#91 の決定): 交差は、ビューポート(または `root` の要素の箱)と対象の箱が実際に重なっているかで決める。Chromium は描画の機会ごとに調べるが、kasumi にはそれが無いので、イベントループ(`check_observers`)で、**監視している対象がある Window が、前回調べたときから変わっていたか、スクロールされていたときだけ**レイアウトして調べる。監視が無い Window は、このためにレイアウトしない。`observe()` は Document が変わっていなくても 1 回調べさせる(最初の通知は必ず来る)。Chromium に合わせた点: 比率がいちばん小さいしきい値に届かなければ `isIntersecting` は false、`rootBounds` の辺は整数に丸める。複数のオブザーバーが呼ばれる順は Chromium でも一定しないので、監視を始めた順にしてある。
- `ResizeObserver`: `IntersectionObserver` と同じ時機(`check_observers`)に、同じ文書の変化の検出に載せて調べる。1 回の確認では、大きさを先に、交差をあとに知らせる(描画の更新の順)。大きさは、枠の箱(`getBoundingClientRect` と同じ箱)から、算出したパディングと枠線を引いて求める。インラインの箱(置換要素を除く)と、描画されない要素は 0x0。Chromium に合わせた点: 監視を始めた対象は、大きさが 0x0 でも最初の 1 回は必ず知らされる。同じ `box` でもう一度 `observe()` しても何も起きない。コールバックが大きさを変えたら、同じ確認の中で 3 回まで知らせ直し、それ以上は次のイベントループに回す(仕様の「深さ」による打ち切りと `ResizeObserver loop` のエラーは無い)。SVG の図形(`getBBox` の大きさ)は見ない。
- Canvas 2D は**描かない**(#184 の決定)。`getContext("2d")` は、プレリュードが最初に求められたときに作る(`makeCanvas`)コンテキストを返し、描く呼び出し(パス、塗り、文字、画像)は受け取って捨てる。canvas に描くアプリ(表計算や文書のエディタ)はコンテキストが無いと起動で止まり、描いた中身はもともとアクセシビリティツリーに現れないので、これで足りる。描画の状態(`fillStyle`、`font`、変換行列、線の破線など)は保存と復元を含めて持ち、許されない値は無視する。色は書かれたまま持つ(16 進だけ小文字にする。Chromium のように解釈して直列化はしない)。`measureText` の幅は、レイアウトが単語に使うのと同じ字幅の近似(`layout::text_advance`、ホスト操作 `textWidth`)で、ほかの寸法はフォントの大きさから出す。`getImageData` は透明な黒、`isPointInPath` は常に偽、`getTransform` は `DOMMatrix` ではなく 6 つの数を持つオブジェクト。`2d` 以外の種類のコンテキスト、`toDataURL` / `toBlob`、`OffscreenCanvas` は無い。スクリーンショットの canvas は空のまま。
- **何を名乗るか**(#205 の決定)は `user_agent.rs` が持つ。User-Agent は、その OS で Chromium が送る削減済みの文字列(Chromium の `docs/user_agent/` の方針どおり、機種名と OS の細かい版を含まない)に、ゴールデンを採った Chromium のメジャーバージョン(`CHROMIUM_MAJOR`。ゴールデンの Chromium を上げたら合わせる)を入れ、末尾に `kasumi/<版>` を足したもの。サイトはこの文字列で配るものを変えるので、Chromium と同じページを受け取るため。リクエストのヘッダ、`navigator.userAgent`、BiDi の `session.new` の `userAgent` が同じ値を返す。User-Agent Client Hints は、ブランドが `Chromium`(同じメジャーバージョン)、`kasumi`、仕様が求める実在しないブランドの 3 つ。信頼できるオリジン(`https:` と、この機械への `http:`。`Url::trustworthy`)へのリクエストに `Sec-CH-UA` / `Sec-CH-UA-Mobile` / `Sec-CH-UA-Platform` を付け、同じ条件の文書に `navigator.userAgentData` を出す(最初に読まれたときに作る)。`getHighEntropyValues` は、機種名と OS の版は空、版はメジャーバージョンだけを返す。`Accept-CH` には従わない(#206)。`navigator.vendor` などの固定値は Chromium と同じ。
- **表示されない文書**(`document.implementation.createHTMLDocument` / `createDocument`、#203)は、ページと同じ木の入れ物(`Document` のアリーナ)の中に、別の根(`NodeData::Document`)として作る。レルムも入れ物も増やさないので、ノードは文書の間を、ふつうの親の付け替えと同じように移る。ノードの文書(`ownerDocument`)は「ぶら下がっている根。どこにも付いていなければ、作った文書」で決める(プレリュードの `documentOf`。別の文書を 1 つも作っていないページでは、常にウィンドウの文書を返すだけ)。こうした文書の中のものはページの木に繋がっていないので、スクリプトは走らず、スタイルシートは効かず、何も読み込まれない(マークアップを安全に解析する場所として使われる)。`isConnected` は、Chromium と違って偽のまま(ウィンドウの文書に繋がっているかだけを見る)。スクリプトが作った doctype の名前と識別子、XML 文書の `contentType` はプレリュードが覚える。`new Image()` は `img` 要素を作るだけで、画像は取得しない。 `DOMParser` も同じ入れ物を使う: ホスト操作 `parseDocument` が、マークアップを文書全体としてパースして新しい根の下に写す(スクリプトは走らない)。`XMLSerializer` はプレリュードが木をたどって書く。

### HTML パーサ

`html/tree_builder.rs` は、仕様の挿入モードを 1 組の規則に畳んだ作りになっている。未対応の範囲は `html/mod.rs` の冒頭に列挙してある。正しさは Chromium の DOM との一致で確かめる(`bun tools/dom-diff.ts <fixture>` が、直列化した Document の差分を出す)。

- 表の中に置かれた表以外の内容は、表の前に移す(フォスターペアレンティング)。挿入先は `Builder::place` が決める。
- `select` は現行の仕様と Chromium に合わせ、専用の挿入モードを持たない。中の `option` / `optgroup` / `hr` が前の `option` や `optgroup` を閉じ、`select` と `input` の開始タグが `select` を閉じる。それ以外のタグは中に入る。
- `template` の中身は、要素の子ではなく `Element::content` が指すフラグメントに入る。スクリプトからは `content`、直列化(`innerHTML`)もそちらを見る。
- SVG と MathML の要素は `Element::namespace` で区別する。名前が同じでも HTML の要素としては扱わない(`a`、`title`、`script` など)。SVG の中の `script` は実行しない。MathML は a11y のロールが未対応で、中身だけが出る。
- **カスタム要素**(HTML §4.13。`fixtures/custom-elements`)は、プレリュードが持つ(最初に `customElements` が触られたときに作る `makeCustomElements`。触らないページは、DOM の操作のたびの確認を払わない)。定義された名前は `Window::custom_names` に入り(ホスト操作 `customDefined`)、パーサはその名前の要素を挿入したところで止まって(`Paused::Custom`)、`__kasumi.customParsed` がコンストラクタとコールバックを走らせてから、中身のパースに進む。仕様ではコンストラクタは属性も置き場所も無い要素に対して走るので、その間だけ属性とツリーの中の位置を外しておく(ツリービルダーは先に全部済ませてしまっているため)。挿入・取り外し・属性の変更の通知は、`insert` / `detach` / `replaceAll` / `attributeChanged` から出す。コールバックは、仕様の「反応のキュー」を持たずに、その操作の終わりにすぐ呼ぶ(1 つの操作が複数の要素に反応を起こすときも、順序は Chromium と同じになる)。`new` と `super()` は `HTMLElement` のコンストラクタが受け、昇格中の要素があればそれを返す。`extends`(組み込み要素の拡張)、フォームに関わる要素(`ElementInternals`)、`adoptedCallback`、`:defined` は無い(#129)。
- `document.write` は、パース中に限り対応する。書かれた文字列は、書いたスクリプトが終わってからパーサの入力の現在位置に差し込む(`html::Parser::write`)。**呼び出しの最中にはパースされない**ので、同じスクリプトの続きからは、書いた要素がまだ見えない(Chromium では見える。ホスト操作の中からスクリプトを評価できないための制限)。読み込みが終わったあとの `document.write` は何もしない。
- 未対応: `frameset`。

## スタイルと a11y ツリー

`Engine::accessibility_tree` は、スタイルを計算し(`style::compute`)、DOM と算出値から `AxNode` の木を作る(`a11y::build`)。**レイアウトは使わない。** ロールは Chromium の内部ロール名。Chromium の a11y ツリーについて実験で分かった規則は [chromium-a11y.md](chromium-a11y.md)。

- **モーダルの `dialog`**(`showModal()`)が開いている間は、いちばん上のものとその中身だけをツリーに入れ、`dialog` に `modal` を付ける。外側は祖先も含めて無視するので、`dialog` は `RootWebArea` の直下に来る(Chromium と同じ)。どれがいちばん上かは `Window::modal` にあり、プレリュードがホスト操作 `modal` で知らせる。文書から外れたものと `open` 属性の無いものは数えない。エージェント向けスナップショットは、Playwright と同じく外側も出す。
- `inert` の部分木は表示したまま a11y ツリーから除く。閉じた `popover` は UA スタイルシートで非表示にする。`contenteditable` の編集モードは子孫に引き継ぎ、`false` で解除する。`editable` は `richtext` または `plaintext`。編集可能な `textbox` は `aria-multiline="false"` がなければ `multiline` になる。
- `innerText` は a11y ツリーと同じ空白処理と文字変換を使い、ブロックの境界で 1 行、段落で 2 行の改行を要求する。隣り合う要求は大きい方を採り、`br` は 1 個ずつ改行にする。文書から外れた要素や `display: none` の部分木を直接読むときは `textContent` を返す。描画用テキストは最初の参照時に作り、スタイルのキャッシュと同じ鍵で再利用する。
- テキストの行は `display` から近似している(`a11y/text.rs`)。ブロックレベルの箱の開始と終了を行の区切りとみなし、空白の畳み込みと行頭・行末の空白の除去を行う。
- 算出しているのは、a11y とレイアウトが使うプロパティだけ。
- **算出結果は Window がキャッシュする**(`Window::computed`)。鍵は Document の改訂番号、届いたスタイルシートの数、`:target` と、スタイルに影響する入力状態。鍵が変わっても、前回の結果から直せるときは直す(下の 2 項)。UA と著者の規則から `:is()`、`:where()`、`:not()`、`:has()` の中も含めて依存を調べ、フォーカス、キーボード操作による `:focus-visible`、`:hover`、`:active` のうち使わないものを鍵から外す。直接の `:focus` と `:focus-visible` がすべて同じ型セレクタを伴えば、その型の要素のフォーカスだけを区別する。セレクタ照合と a11y には実際の状態を渡す。
- **入力状態だけが変わった場合**、状態の疑似クラスが右端の複合セレクタに直接現れる規則について、移動前後の要素と祖先で照合結果を比べる。結果が同じなら鍵だけを更新する。差が色の指定だけなら、該当要素と継承先の部分木で疑似要素を含めてカスケードをやり直す。描画の被覆が変わらない場合はレイアウトを再利用し、スクリーンショットは新しい色で描く。祖先や関数内の状態セレクタ、コンテナクエリ、色以外の指定の変化などは、下の「DOM が変わった場合」と同じ手順(変更の記録が空のもの)に進む。[クリックの計測](profiling_notes.md#click)
- **DOM が変わった場合は、変わった部分と、それに依存しうる要素だけを計算し直す**(#241。`AuthorStyles::update`)。前回の算出結果(`Styles`)をその場で直す。詳しくは次の「DOM の変更とスタイルの部分計算」。
- **解析したスタイルシートも Window がキャッシュする**(`Window::authored`)。スクリプトは Document を何度も書き換えるが、スタイルシートの中身はほとんど変わらない。`style` 要素のテキストと `link` の宛先、届いたスタイルシートの数のハッシュが同じあいだは、解析した規則とその索引を使い回す(大きなスタイルシートを持つアプリで、Document が変わるたびの再計算が 240 ミリ秒から 30 ミリ秒になった。#204)。 取得回数と解析回数、文書を破棄したときの規則の解放は[ローカルで計測できる](profiling_notes.md#css)。
- **解析の結果はシートごとに持つ**(`Window::parsed`)。上のハッシュが変わってシートを集め直すときも、解析し直すのはテキストが変わったシートだけで、残りは前回の結果(`css::Stylesheet`)をそのまま並べる。CSS-in-JS が `style` を 1 つ足したり規則を 1 件足したりするたびに、変わっていない外部シートまで解析し直さないため(#239)。[計測](profiling_notes.md#sheet-changes)。
  - `css::Stylesheet` は文書に依らない: 規則、`@import` の宛先、そのシートが名付けた `@layer`(シートの中での順)だけを持つ。文書の側(`AuthorStyles`)は、シートを文書の順に並べるときにレイヤーの名前を文書のレイヤーの後ろに合流させ(`Layers::merge`。無名のレイヤーは合流のたびに別のレイヤーになる)、シートごとにレイヤーの対応と規則の通し番号の始まりを覚える。規則そのものは写さず、シートと共有する(索引は通し番号で規則を指し、通し番号からシートを引く表を規則 1 件あたり 4 バイトで持つ)。`@import` したシートのレイヤーと規則は、これまでどおり取り込んだシートのレイヤーの後、規則の前に入る。
  - 手がかりはシートの出どころ(`SheetSource`: `style` / `link` 要素、外部シートの URL、`adoptedStyleSheets`)とテキスト。要素のシートはテキストのハッシュと長さが同じなら使い回す。外部シートは応答が届いたときに前の結果を捨てる(同じ文書で同じ URL を取り直すことは無い)。
  - テキストの後ろに文字が足されただけのとき(`appendSheetRules`、無効にしていたシートを戻したとき)は、足された分だけを解析して前の結果に繋ぐ。前のテキストが規則やブロック、コメントの途中で終わっていたときは、全体を解析し直す。
  - 集め直したときに使わなかったシート(外された `style` や `link`、`media` が合わなくなったシート)の結果は、その場で捨てる。`media` が合うようになれば解析し直す。
  - 規則の索引はシートごとには持たず、集め直すたびに文書の全規則から作り直す(規則 1,000 件で約 0.1 ms)。文書をまたいで共有する単位(#229)は `css::Stylesheet`。
- 規則は、セレクタの右端の複合セレクタが要求する id / クラス / タグ名で索引を作り、要素ごとに候補だけを照合する。候補のうち、祖先に要る id / クラス / タグ名(子孫結合子・子結合子の左側のもの)を祖先が持っていないセレクタは、祖先をたどらずに捨てる(要素ごとに祖先の特徴を 512 ビットのブルームフィルタで持つ)。カスケードの順序は「オリジンと重要度 → レイヤー(`@layer`)→ 詳細度 → 出現順」。 計測ビルドでは `KASUMI_STYLE_TRACE=unfiltered` で祖先による除外だけを止められる。
- `@supports` は「Chromium が対応しているか」を答える。プロパティと値の一覧は持たないので、他のエンジンのベンダープレフィックスが付いたものだけを非対応とみなす近似(`css/supports.rs`)。
- `@container`(#80): 条件にはコンテナの大きさが要るので、**スタイル計算 → レイアウト → スタイル計算**の順に 2 回計算する。1 回目は `@container` の中の規則を効かせずに計算し、その結果でレイアウトして、コンテナ(`container-type` が `inline-size` / `size` の要素)の内容領域の大きさを取る。2 回目はその大きさで条件を判定する。2 回目が走るのは、`@container` の規則とコンテナの両方がある Document だけで、Document 全体を計算し直す。1 往復だけなので、クエリの結果で大きさが変わるコンテナが入れ子になっていると、内側の判定は 1 回目の大きさのまま。条件は幅と高さ(`min-` / `max-`、範囲の書き方、`and` / `or` / `not`)だけで、`style()` や `orientation`、コンテナ相対の単位(`cqw` など)は無い。a11y ツリーがレイアウトに触れるのはこのときだけ。
- 一致した宣言は要素ごとに 1 回だけ安定ソートし、カスタムプロパティの解決と通常の宣言の適用で同じ順序を使う。`em` の基準になるフォントの大きさとファミリーを先に決め、`font` の残りは解析結果を保持して元の順番で適用する。
- カスタムプロパティ: 要素ごとの値の表は `Styles::custom` に持ち、自分で設定していない要素は親の表をそのまま共有する(`Rc`)。値の中の `var()` は設定した要素のところで置き換えておく。普通のプロパティの `var()` は、カスケードの順に並べる前に宣言ごと置き換える(`substitute_declarations`)。値が決まらない `var()` を含む宣言は、仕様どおり `unset` として扱う。`@property` と、`getComputedStyle().getPropertyValue("--x")` は無い。
- 書体が総称の `monospace` だけのとき、既定の文字の大きさは 16px ではなく 13px(Chromium の挙動)。`Style::size_origin` が大きさの出どころを覚えていて、キーワード(`medium` など)は書体に合わせて引き直し、キーワードや相対値に対する相対値(em、%)は書体が monospace に変わるときに 13/16 倍(戻るときは逆)にし、長さ(px、rem)で決まった大きさとその子孫は変えない。このため `font-family` も `font-size` と一緒に先に当てる。
- `font` の一括指定は、大きさだけを `font-size` と同じ順番で先に決め(em の基準になるため)、太さ・書体・行の高さは他の宣言と同じ順番で当てる(`font_shorthand`)。書体が無いなど正しくない値は全体を無視する。システムフォント(`caption` など)は既定の大きさの sans-serif にする。単位の無い `line-height` は倍率のまま継承し、要素ごとの文字の大きさに掛ける。
- `::before` / `::after` / `::marker` の `content` は、要素とは別に `Styles::generated` に持つ。カウンタ(`counter-reset` / `counter-increment` / `counter()` / `counters()`、リストの暗黙の `list-item`)と引用符の深さ(`open-quote` など、`quotes`、言語ごとの既定)は、全要素のスタイルが出たあとに木を文書順にたどって解決する(`resolve_generated`)。疑似要素自身の `counter-increment` / `counter-reset` は、その要素の子として扱う。カウンタの書式は定義済みのもの(decimal、decimal-leading-zero、roman、alpha / latin、lower-greek、disc / circle / square、none)だけで、`@counter-style` は持たない。a11y は生成された文字を `StaticText` として出す。レイアウトでは、`::before` / `::after` の箱とその中の文字に、Document のノードの数より先の番号を仮の `NodeId` として振り(`layout.rs` の `Origin`)、要素の子の前後に普通の箱として並べる。`content` が空でも箱はできる。ヒットテストでは元の要素に戻す。
- **スクリプトが書き換えたスタイルシート(CSSOM)は、テキストにしてエンジンに戻す。** `CSSStyleSheet` と規則のオブジェクトはプレリュードにあり、スクリプトが見たときにだけシートのテキストから作る。`insertRule` などで変わったシートは、規則を並べ直したテキストを `setSheetRules` で渡し、以後はそれがその `style` / `link` 要素の中身の代わりになる(`Window::sheet_rules`)。CSS-in-JS は規則を 1 件ずつ数百回足すので、足すたびの仕事を足した分だけにする: 規則の本体は `cssText` の形に 1 度だけ整えて書かれたままの文字列と置き換え(スクリプトが宣言を書き換えたら整え直す)、シートの末尾に足した規則は、それだけを `appendSheetRules` で渡してエンジンが持つテキストの後ろに繋ぐ。途中への挿入、削除、`selectorText` や宣言の書き換え、`disabled`、入れ子の規則の変更は、整えてある本体を繋いだシート全体を渡し直す。[計測](profiling_notes.md#cssom-rules)。`adoptedStyleSheets` のシートは、要素のシートのあとに効く(`Window::adopted_rules`)。`style` 要素のテキストが変わると、シートは作り直しになる。規則の中身は書かれたままの文字列で持ち、ブラウザのように正規化した形(`rgb(...)` など)にはしない。

### DOM の変更とスタイルの部分計算

React などのページは読み込み後も DOM を書き換え、すぐに寸法を読む。そのたびに文書全体を計算し直さないために、Document は「何が変わったか」を記録し、スタイルは記録にある要素と、それに依存しうる要素だけを計算し直す(#241 の決定)。レイアウトは、その変更が箱に届かないと分かるときに前の結果を使う。[スタイルの計測](profiling_notes.md#partial-style)、[レイアウトの計測](profiling_notes.md#kept-layout)

**変更の記録**(`dom::Change`、`Document::take_changes`)。Document を変える `&mut self` のメソッドが、改訂番号を変えるのと同じ場所で 1 件ずつ記録する。

| 記録 | いつ |
| --- | --- |
| `Element(要素)` | 要素の属性か状態(値、チェック)が変わったかもしれない(`element_mut`)。どの属性かは持たない |
| `Inserted(親, 子)` / `Removed(親, 子)` | 子の並びにノードが入った・外れた。移動は `Removed` と `Inserted` の 2 件 |
| `Emptiness(親)` | コメント以外の最初の子が入った、または最後の子が外れた(`:empty` が変わる) |
| `Shown(ノード)` | そのノード自身の見え方が変わったかもしれない: テキストの中身(`set_data`、テキストの連結)、または要素の属性と状態のうち、レイアウトが箱を作るのに読むもの(`dom::SHOWN_ATTRIBUTES`: `type`、`value`、`placeholder`、`width`、`height`、`size`、`multiple`、`min`、`max`、`checked`、`colspan`、`rowspan`、それに値とチェックの状態)。スタイルは見ない。レイアウトのための記録 |

- 属性を 1 つだけ変える経路(`setAttribute`、`removeAttribute`)は `Document::attribute_mut` を通り、その属性が上の一覧にあるときだけ `Shown` を足す。それ以外の `element_mut` は、何が変わるか分からないので `Element` と `Shown` の両方を記録する。`layout.rs` は属性を `shown_attribute` からしか読まず、一覧に無い名前を読むと debug ビルドで止まる(一覧とレイアウトが食い違わないようにするため)。
- 記録は `take_changes` が最初に呼ばれるまで始めない(パース中の文書は記録しない)。1,024 件を超えたら記録をやめて「分からない」にする。ツリーの外にあって検証の結果を変えるもの(`setCustomValidity`、`pattern` の結果)が変わったとき(`invalidate_styles`)も「分からない」にする。「分からない」のときは全体を計算し直す。
- CSSOM でスタイルシートが変わったとき(`sheets_changed`)は、改訂番号だけを変えて記録は続ける。シートが変わったことは、集め直した著者の規則(`AuthorStyles`)から分かる(下の「スタイルシートに規則が足された場合」)。
- 記録を読むのは `Window::styles` だけで、読むたびに「その改訂番号から」の記録を始め直す。算出結果の改訂番号と記録の始まりが一致しないときは使わない。

**何を計算し直すか**。要素に「自分だけ」か「部分木ごと」の印を付け、浅い要素から順に計算する。「自分だけ」の要素は、算出値(`Style`)、カスタムプロパティ、grid の定義のどれかが前と違ったときだけ子へ進む(継承)。grid の定義か `display: contents` かどうかが変わったときは部分木ごとにする(grid 項目の配置は、`contents` を飛び越えた先のコンテナで決まるため)。

| 変更 | 印 |
| --- | --- |
| `Element(E)` | E の部分木(子孫結合子と継承)。兄弟結合子(`+` `~`)を使う規則があれば、E より後ろの兄弟。`:has()` があれば E の祖先 |
| `Inserted` / `Removed`(要素) | 入った要素の部分木。兄弟結合子か `:nth-child()` の仲間(`:first-child`、`:only-child`、`-of-type` を含む)を使う規則があれば、同じ親の子すべて。`:has()` があれば親とその祖先 |
| `Emptiness(P)` | `:empty` を使う規則があれば、`Element(P)` と同じ |
| 入力状態(`:hover`、`:active`、`:focus` の仲間)が前回と違う | 前後の要素とその祖先。状態の疑似クラスを持つ複合セレクタの右に兄弟結合子がある規則(`input:focus + label`)があれば、それぞれの後ろの兄弟も。状態の要素を含む部分木が入った・外れたときは、その親と祖先 |
| 外れて文書に繋がっていない部分木 | 計算せず、持っていた結果を消す |

- 兄弟や祖先に付ける印は、ふつう「自分だけ」。ただしその要素が、右端以外にあって兄弟に依存する複合セレクタ(`li:first-child a`、`.a + .b .c` の `.b`)、右端以外の `:has()`(`.card:has(img) .title`)、右端以外の状態の疑似クラス(`a:hover span`)のどれかに当てはまりうるときは「部分木ごと」にする。当てはまりうるかは、その複合セレクタが要求する id / クラス / タグ名を要素が全部持っているかで決める(規則の索引と同じブルームフィルタ。id もクラスもタグ名も無い複合セレクタは、どの要素にも当てはまりうる)。依存は、UA と著者の全セレクタを `:is()` / `:where()` / `:not()` / `:has()` の中まで 1 度だけ調べて持つ(`css::Structure`。`AuthorStyles` と同じ寿命)。
- `::before` / `::after` / `::marker` は要素と一緒にカスケードし直す。カウンターと引用符は文書順の状態なので、`counter()` / `counters()` / 引用符を含む `content` が文書に 1 つでもあれば、木を 1 度たどって全部を解決し直す(照合はしない)。無ければ、計算し直した要素の分だけを差し替える。`display: none` かどうかが変わった要素があるときも、たどり直す。そのために、要素ごとのカウンターの指定、`quotes`、解決前の `content` を `Styles` に残す(それらを持つ要素の分だけ)。
- 計算し直す要素の祖先の特徴(ブルームフィルタ)は、その更新のあいだだけ、たどった祖先の分を覚える。要素ごとに常に持つものは増やさない。

**スタイルシートに規則が足された場合**。CSS-in-JS は読み込みのあとも規則を足し続け、Next.js などは遷移のたびに外部シートを足す。規則が足されただけなら、足された規則のセレクタに一致する要素(疑似要素の規則なら、その元の要素)に「自分だけ」の印を付ける。残りは上と同じ手順で、算出値やカスタムプロパティが変わった要素から子へ進む。元からあった規則は、互いの順序もレイヤーも変わらないので、足された規則に一致しない要素のカスケードは変わらない。

- `author_styles` がシートを集め直すとき、前の `AuthorStyles` の輪郭(`style::Outline`: シートごとの通し番号 `css::Stylesheet::serial`、規則の数、レイヤーの対応)を取っておき、新しいほうと比べて「足された規則の位置」を求める(`AuthorStyles::follow`、結果は `AuthorStyles` が持つ `Since`)。前のシートそのものは持ち続けない(末尾への追加をその場で解析するには、シートがほかから参照されていてはいけない)。
- 足されたと言えるもの: 新しいシート(`style` / `link` 要素、届いた外部シート、`@import` の先)、同じシートの末尾に足された規則(`appendSheetRules`)、テキストごと渡し直されたシートで、前の規則がすべて同じ順に残っているもの(途中への `insertRule`。規則を 1 件ずつ比べる `css::Stylesheet::grown_from`。何か所に足されていてもよい)。
- シートの並びが変わったとき(`style` 要素を動かした)は、元の順のまま残せるシートを規則の数が最も多くなるように選び、残りのシートの規則を足されたものとして扱う。順序が入れ替わった規則の組は、必ず片方が「足された」側に入る。
- 足された規則で算出値が変わった要素は、DOM の変更で変わった要素と同じく `Damage` に数える(下の「レイアウト」)。色だけを変える規則なら前のレイアウトを使い続け、寸法に効く規則ならレイアウトをやり直す。
- 前回スタイルを計算したあとに 2 回以上集め直したときは、足された規則を引き継ぐ(`Window::computed_with` が、算出結果がどの `AuthorStyles` のものかを持つ)。
- 足された規則が依存(兄弟結合子、`:has()`、状態の疑似クラスなど)を増やしても、依存は新しい `AuthorStyles` で調べ直すので、同時に起きた DOM の変更の印は新しい規則を含めて付く。入力状態の鍵が変わった分(初めて `:hover` を使う規則が足された、など)は、入力状態の変更として印が付く。
- 次のときは全体を計算する: 規則が減った(シートが外れた、`deleteRule`、宣言やセレクタの書き換え、`disabled`)、文書のレイヤーの並びが変わった(足されたシートが新しい `@layer` を名付けた)。`@container` の規則が 1 つでもあれば、下の条件で全体になる。`@font-face`、`@keyframes`、`@property` は規則として持たないので、足されても何も変わらない。`@media` は解析のときに判定が済んでいる(合わない規則は持たない)。

**全体の計算に戻す条件**。判定できないとき、または部分計算が正しいと言えないときは、これまでどおり文書全体を計算する。計測ビルドは、戻した理由を `style compute … reason=<理由>` に出す([理由の一覧と実ページでの内訳](profiling_notes.md#style-fallbacks))。

- 前回の算出結果が無い。変更が記録されていない(上の「分からない」)。
- スタイルシートから規則が減った、または文書のレイヤーの並びが変わった(上の「スタイルシートに規則が足された場合」)。
- `@container` の規則がある(条件にレイアウトが要る)。
- `:valid` / `:invalid` を使う規則がある(ラジオボタンの組、フォームの所有者、`fieldset` など、依存が木の広い範囲にわたる)。
- `:has()` の依存が部分木に収まらない: 引数が兄弟結合子で始まる(`:has(+ x)`、`:has(~ x)`)、`:has()` を持つ複合セレクタの右に兄弟結合子がある(`x:has(a) + y`)、引数の中の `:is()` などが結合子を含む。
- `:target` の指す要素が変わった。
- ルート要素が入れ替わった(文書の直下の要素の増減)。
- 印が付いた要素(「部分木ごと」ならその中の要素も数える)の合計が、前回スタイルを持っていた要素の半分を超える(`body` のクラスを変えた、`input:focus ~ *` のような規則があって入力状態が変わった、など)。全体を計算するほうが安い([計測](profiling_notes.md#partial-style))。

全体の計算に戻すのは性能の問題で、結果は変わらない。どの規則がどの条件に当たるかをより細かく見ること(属性ごとの依存、`:valid` の範囲)は、必要になってから。

**正しさの確かめ方**。計測ビルドに `KASUMI_STYLE_CHECK` を渡すと、部分計算のたびに全体も計算して比べ(全要素の算出値、カスタムプロパティ、コンテナ、grid、生成された内容)、`style check same` / `style check differs …` を出す(値がファイルのパスならそこに追記、`stderr` なら標準エラー)。違っていたら全体の結果を使う。全テストをこのモードで走らせて、`differs` が無いことを確かめる([手順](profiling_notes.md#partial-style))。

**レイアウト**(第 2 段)。レイアウトの結果(`Window::laid_out`)は、算出結果と同じ鍵で持つ。部分計算(`AuthorStyles::update`)は、その更新が前のレイアウトにとって何を意味するか(`style::Damage`)と、レイアウトから見て変わったかもしれないノード(`stale`。下の 3)を返す。`Window::styles` は `Layout` でなければ、前のレイアウトを今の文書のものとして持ち続ける(鍵だけを付け替える)。`Layout` なら、次にレイアウトを聞かれたときに、変わったノードを含む箱だけを配置し直す。全体の計算に戻したときは、レイアウトも何も無いところからやり直す。

| `Damage` | いつ | レイアウト |
| --- | --- | --- |
| `None` | レイアウトが読むものが何も変わっていない | そのまま使う |
| `Paint` | 変わったのは色だけ(文字色、背景色、枠線の色、影の色の色相。不透明度は同じ)。矩形の数も位置も同じ | そのまま使う。持っている矩形の色は古いままにする(色を読むのはスクリーンショットだけで、毎回レイアウトし直す) |
| `Layout` | それ以外 | 変わったノードを含む箱を配置し直す(下の 3) |

レイアウトが読むのは、箱を持つノードの木、テキスト、`SHOWN_ATTRIBUTES` の属性と状態、要素ごとの算出値、grid の定義、`::before` / `::after` の内容と算出値。それぞれを次のように見る。

- 算出値: 計算し直した要素ごとに、前と後を比べる。同じなら `None`。色相と、レイアウトが読まない `cursor`、`pointer-events`(ヒットテストがその場で読む)だけが違うなら `Paint`。grid の定義が違えば `Layout`。
- 生成された内容: 更新の前後の全体を比べる(内容が同じで算出値の違いが色相だけなら `Paint`)。
- 変更の記録: 文書に繋がったノードの `Shown`、繋がった親への `Inserted` / `Removed`(コメントを除く)は `Layout`。繋がっていないノードの変更は数えない(切り離した木の組み立て)。
- **箱を持たない場所の変更は数えない。** 自分か祖先に `display: none` の要素があるノード(`head` の中の `script` / `meta` / `title`、隠してある部分木)は、レイアウトがたどらない。算出値の比較では祖先だけを見る(その要素自身が `display: none` になった・でなくなったのは `Layout`)。`select` は中の `option` のテキストから幅を決めるので、`select` の中は `option` が `display: none` でも数える。

1. ✅ 文書に繋がったノードが何も変わらず(テキストも)、算出値が 1 つも変わらなかったときは、前のレイアウトをそのまま使う。
2. ✅ 色だけが変わったときも、そのまま使う(入力状態の色の変更で既にしていることを、DOM の変更にも広げた)。`visibility`、`opacity`、`z-index`、`box-shadow` のずれなど、色以外の「位置に効かない」プロパティは `Layout` に入れてある(矩形の数や重なりの順序が変わりうる)。
3. ✅ 配置結果を木で持ち(#241 の決定、案 B)、変わったノードを含まない箱は、前のレイアウトと同じ入力で聞かれたら、前の配置結果とその部分木をそのまま使う。仕組み、使い回す条件、Window が持つものとその上限は、「レイアウトと描画」の「フラグメントの木」と「レイアウトをまたぐ使い回し」。

**変わったノード**(`Window::stale`)。スタイルの更新のたびに足し、レイアウトしたら空にする。ここに無いノードは、自分の箱も、テキストも、子の並びも、前のレイアウトのときと同じ。

| 何が | どのノード |
| --- | --- |
| 算出値(`Style`)か grid の定義が前と違う要素(色だけの違いも。部分計算が計算し直した要素ごとに比べる) | その要素 |
| `::before` / `::after` の内容か算出値が違う(カウンターの番号が変わった場合を含む。木をたどり直したときは全部を前と比べる) | 元の要素 |
| `Shown(ノード)`: テキストの中身、レイアウトが読む属性と状態 | そのノード |
| `Inserted(親, 子)` / `Removed(親, 子)` | 親。動いた部分木は、算出値が変わらなければ中身は同じなので、そのまま使える |
| 入力状態で色だけが変わった(`update_colors`) | カスケードし直した要素すべて |
| スタイルを全体計算に戻した、変更が記録されていなかった | すべて(前の木を捨てる) |

`display: none` の中かどうかは見ない(`Damage` は見る)。余分に足しても、配置し直す箱が増えるだけで結果は変わらない。

**レイアウトの正しさの確かめ方**。計測ビルドに `KASUMI_LAYOUT_CHECK` を渡すと、前のレイアウトを使い続けるたび、また前のレイアウトから作るたびに、何も使い回さない全体のレイアウトをして比べ(全矩形の位置と寸法、順序、`fixed`、レイヤー、当たり判定の領域とテキスト、角の丸みと輪、色の不透明度。前のレイアウトから作ったときは色そのものも。使い続けたレイアウトの色相は比べない)、`layout check same` / `layout check differs …` を出す(`KASUMI_STYLE_CHECK` と同じく、値はファイルのパスか `stderr`)。違っていたら全体の結果を使う。`KASUMI_STYLE_TRACE=relayout` は、前のレイアウトを使わずに毎回やり直す(前後の計測用)。

## エージェント向けスナップショット

エージェントに渡すのは Chromium のツリーそのものではなく、ref を振って削いだスナップショット(`Engine::snapshot`、`snapshot/`)。形は Playwright の ARIA スナップショット(AI モード)に合わせる(#175 の決定)。独自の形にすると正解が決められないが、Playwright の出力ならゴールデンにでき、Playwright MCP に慣れたモデルがそのまま読める。

- 規則(ロール、名前、どの generic を畳むか、どの名前を省くか、YAML の引用)は Playwright の `ariaSnapshot` の実装(Apache-2.0)を読んで同じ手順にしてある。Chromium のツリー(`a11y/`)とはロールの名前も削ぎ方も違うので、別の木として DOM から作る。
- ref(`e1`, `e2`, …)は、箱が見えて `pointer-events` が `none` でない要素に振る。同じ要素は、ロールと名前が変わらないあいだ同じ ref を保つ。Document が替わると 1 から振り直す。対応は Window が持つ(`Window::refs`)。
- 名前の計算と `aria-owns` が参照する ID は、ラベルを集める走査で木の順に最初の要素を記録する。索引は 1 回の取得中だけ使う。非表示の参照先や循環があると経路で結果が変わるので、名前とその出所は経路ごとに求める。
- **レイアウトを使う。** 箱が見えるかどうかにレイアウトの結果が要るので、スナップショットを取るとレイアウトが走る(a11y ツリーは走らない)。クリックにも使える完全な矩形列を Window に残す。`Page::new` は自分の箱と子孫を含む範囲をノード番号で引ける配列に集計する。
- **canvas に描くアプリ**(表計算、文書エディタ)の中身は、Chromium のツリーにも無い。エンジンは canvas に描かれた文字を拾ったり、`aria-live` の変化を別に返したりはしない(#185 の仮決定)。そういうアプリは、選んでいるセルや行を普通の部品(名前ボックス、数式バー)や `aria-live` の文として DOM に出すので、操作のあとにツリーを取り直せば読める。実物の Google スプレッドシート(名前ボックスと数式バー)とドキュメント(Ctrl+Alt+Z で読み上げの対応を有効にしたあとの `aria-live`)で確かめた。
- 未実装: iframe の中身は入らない(#194)。読み込んでいない画像の箱(#191)、SVG と MathML の箱(#192)、表の CSS などの箱(#193)が Chromium と合わない。該当するページは `fixture.json` の `snapshot: failing`。

## レイアウトと描画

レイアウトは、見られる瞬間にだけ走る: スクリーンショット、入力のヒットテスト、レイアウトを聞く API、`IntersectionObserver`、`ResizeObserver`、`@container`。`Engine::screenshot` は、スタイル計算 → レイアウト → 描画 → PNG 化を行う。`document` なら Document 全体(幅はビューポート、高さは中身まで)を、`clip` は矩形か要素の箱で切り出した部分を返す。ビューポートの絵は Document がスクロールされた位置のもので、`clip` の矩形はその絵の中の座標。Document 全体の絵では、固定された箱は今見えている位置(スクロール位置を足したところ)に描く。縮小とぼかしは比較する側が行う。

- `layout.rs`: 配置の結果は箱の木(`FragmentTree`。次の「フラグメントの木」)で、読む側に渡すのは、それを平らにした塗りつぶす矩形の列(表示リスト)。各ボックスは自分の枠の左上を原点に矩形を作り、親が配置する。塗る矩形と一緒に「この要素はここにある」という見えない矩形(`Rect::area`)を出す: 要素の箱ごとに 1 つ、インライン要素は単語ごとに 1 つ。ヒットテスト(`layout::hit`)はこれを引く。
  - ブロックとインラインのフロー(幅の決定、余白の相殺(負のマージンを含む。`Margin` が正の最大と負の最大を別々に持つ。フロート・`overflow` で切る箱・inline-block・絶対配置の箱は、子の余白を外に通さない)、自動マージン、行の折り返し、`min-` / `max-` の寸法)
  - flex コンテナ(伸縮、折り返し、主軸と交差軸の揃え、`gap`、自動マージン、縦方向)。縦方向は、高さ(`height`、または中身より大きい `min-height`)の余りを `flex-grow` の比で配る。縮める方(`flex-shrink`)と `flex-basis` は縦方向では見ていない
  - 横方向の flex は、項目を 3 通りに配置する: 幅が決まっていない項目の max-content を測るとき、決まった幅で置くとき、stretch で高さを強制するとき。項目が flex コンテナだと、そのたびに中の項目も同じことをするので、入れ子の深さで掛け算になる。これを避けるため、別の項目の中にある項目の配置結果を、条件(項目、包含ブロックの幅、強制された幅と高さ)ごとに取っておき、同じ条件ならそれを使う(`Layout::item`。max-content は幅だけを `Layout::item_max_content` が取っておく)。箱の配置は、この条件と、横にあるフロート(flex コンテナは独自の整形コンテキストなので、項目には渡らない。渡っていたら使い回さない)、文書とスタイルにしか依らない。取っておくのは配置結果の値(`Fragment`: 寸法、余白、ベースライン、木の中の節の番号)と、その項目のために数えた箱の数だけで、矩形は写さない: 木の節は置かれる場所に依らないので、同じ節を別の親から指せる。木の順を表す通し番号(`Layout::sequence`)だけは配置した時点に依るので、使うたびに、その場所の番号から数えた箱の数だけ進める(節の中の順は親からの差で持っているので、付け直すものは無い)。取っておいたものは、いちばん外側の横方向の flex を配置し終えたところで捨てる(1 回のレイアウトをまたがない)。表、grid、縦方向の flex、中身に合わせる箱(`fit`)が子を配置し直す分は、使い回さない。計測は [プロファイリングノート](profiling_notes.md#入れ子の-flex-の配置回数238)
  - 表では、列幅と行高を測る 2 回は寸法が決まったところでセルの処理を終え、仮の子孫の描画レイヤーを破棄する。最終配置でセルの背景や枠も作る。描画順を決めるキーは同じレイヤーの矩形が共有する。
  - 表の自動レイアウト(列幅は中身から決め、幅の指定があれば比例配分。`border-collapse`、`border-spacing`、`caption`、`colspan`、`rowspan`、セルの `vertical-align`)
  - grid コンテナ。列と行の指定(px / % / fr / `repeat()` / `minmax()` / `auto-fill`、`min-content` / `max-content` / `fit-content()`)、`gap`、自動配置(§8.5 の順。`grid-auto-flow` の `column` と `dense`)、テンプレートの外の暗黙の列と行(`grid-auto-columns` / `grid-auto-rows`)、線の番号・`span`・名前での配置(`grid-template-areas`、`[名前]`)、`justify-items` / `justify-self` / `place-items` / `place-self`。名前は、スタイル計算のときにコンテナの `Grid` を引いて線の番号に直す(`grid_placement`)ので、レイアウトは番号しか知らない。行の `fr` はコンテナの高さが決まっているときだけ分け合い、そうでなければ中身の高さ。`min-content` は一番長い単語の幅で近似する。幅が足りないときに `auto` の列を縮めること、テンプレートより前(線 1 より手前)の暗黙の列、`subgrid`、`masonry` は無い
  - `position: relative` のインラインの箱は、その語と中の箱を 1 つの層にして `z-index` とずらしを効かせる(`inline_items`)。インラインの箱自身の背景・枠・padding・横の margin は、箱の始まりと終わりを行の中の項目(`Inline::Start` / `Inline::End`)にして扱う: 左右の縁は行の中で幅を取り、背景と枠は箱がある行ごとに、文字の上 0.9em から下 0.25em までの範囲に padding と枠を足した矩形として描く(行の高さには効かない)。行をまたぐ箱は、最初の行にだけ左の縁、最後の行にだけ右の縁が付く。外側の箱を先に描く。`box-decoration-break` と、インラインの箱のヒットテスト(語の無い padding の部分)は無い
  - 行の中の縦位置: 行は「ベースラインより上」と「下」の最大から高さを決める。箱のベースラインは、中の最後の行のもの(無ければ下端)。`vertical-align` の `top` / `middle` / `bottom` / `text-top` / `text-bottom` / 長さ
  - `position: relative` / `absolute` / `fixed`。絶対配置・固定配置の箱(`out_of_flow`)は、包含ブロック(位置指定された祖先のパディング箱、無ければビューポート)から寸法と位置を決める(CSS 2 §10.3.7、§10.6.4): `left` と `right` があって幅が `auto` なら幅を、`top` と `bottom` があって高さが `auto` なら高さを、その間いっぱいにする。高さと `min-height` / `max-height` のパーセントは包含ブロックの高さに対する。置換要素は固有の寸法を保つ(§10.3.8、§10.6.5)。両側と寸法が決まっているときは、`auto` のマージンが余りを分け合う(両方なら中央)。それ以外の `auto` のマージンは 0。伸びた幅に `min-width` / `max-width` が効かないこと、中身で決まる高さでパーセントの `min-height` / `max-height` が 0 になることは未実装(#243)
  - float は簡易版。フロートを現在位置の左右に置き(入らなければ先に終わるフロートの下へ)、横にある行を短くする。後続のブロックの中の行にも、フロートの位置を子のフローに渡して効かせる(`Layout::ambient`)。独自の整形コンテキストを持つブロック(`overflow` が `visible` でないもの、flex、grid、表)はフロートの横に幅を縮めて置く 自分でフロートを包まない箱(整形コンテキストを作らない箱)の中のフロートは、箱の下にはみ出す分を外のフローに返す(`Fragment::floats`)。高さ 0 の箱に 1 つずつ入ったフロートも、同じ側に並ぶ。
  - フォーム部品は Chromium の既定寸法を持つ置換要素として扱い、値やチェックの有無を塗り分ける
  - 重なりの順序: 位置指定された箱(と `opacity` が 1 未満の箱)は、自分の矩形を「レイヤー」にする。`z-index` を持つものは重ね合わせコンテキストで、中のレイヤーを抱え込む。木を平らにするときに、コンテキストごとに「負の `z-index` → フローの中身 → その他を `z-index` と木の順」で矩形を並べ替える(`layout::stack`)。`Rect::area` も一緒に並ぶので、ヒットテストも同じ順序に従う
  - ヒットテスト(`hit`)は、点にある矩形を上から順に見て、最初の要素を返す。`pointer-events: none` の要素は飛ばす。`overflow` が `hidden` / `clip` の箱が切り落とす部分も無いものとする(箱が包含ブロックの系列に入っていない絶対配置の子孫は、切られない)。`auto` / `scroll` の箱は切らない(仮決定: 箱の中のスクロールが無いので、切ると中身に届かなくなる)。塗るほうの切り抜きは未実装(#67)。
  - 装飾: `border-radius`(背景は角を丸めて塗り、四辺が同じ枠線は輪として塗る)、`opacity`(矩形ごとに透明度を掛ける近似)、`box-shadow`(外側の最初の影を、ぼかしの幅に広げた数枚の半透明の矩形で)、枠線の `dashed` / `dotted` / `double`(線の濃さを下げる)、下線と取り消し線
  - 箱ごとのスクロール(#136)と、`overflow` で切り抜かれる部分を塗らないこと(#67)は未実装
- **文字はグリフとして描かない。** 単語ごとに、文字種ごとの平均字幅(Chromium で実測した値)から幅を決め、x ハイトの帯を文字色の半透明で塗る。縮小してぼかすと、文字のある場所と濃さが Chromium とおおよそ合う。フォントファイルは読まない。行の折り返しは簡易規則(空白で折る、日本語は文字間で折る)。
- 画像はまだデコードしない。寸法だけ確保して灰色で塗る(#15)。
- `paint.rs`: 矩形を RGB のキャンバスに重ね、PNG にする。圧縮は固定ハフマン符号と同一バイトの連続だけの簡易な DEFLATE で、白い面の多い画面なら数十〜百 KB 程度になる。

レイアウトの調整には `bun tools/image-scores.ts [fixture...]` が使える。各フィクスチャのスコアを出し、`*.actual.png` を残す。

### フラグメントの木

配置の結果は木で持ち(`layout::FragmentTree`)、表示リストは木を平らにして作る(`FragmentTree::flatten`)。矩形の列を直接組み立てる経路は無い(#241 の決定、案 B)。DOM が変わったときに、変更のあった箱だけを配置し直し、残りの箱の部分木をそのまま使うための形(次の「レイアウトをまたぐ使い回し」)。[計測](profiling_notes.md#fragment-tree)

**節**(`BoxNode`)は箱 1 つ。要素の箱、`::before` / `::after` の箱のほかに、匿名の箱がある: インラインの並びを行に分けたもの(`Layout::inline` が作る。行の箱 1 つずつは節にしない)、ビューポート(根)、あとで述べる「包み」。節は、自分の矩形と、中に置かれた箱(`Child`)を持つ。

| 節が持つもの | 何か |
| --- | --- |
| 自分の矩形 | その箱自身が塗るもの: 影、`Rect::area`、背景、枠線、リストのマーカー、フォーム部品の絵。行の節では、インラインの箱の背景と枠、単語(`area` と帯、下線)。表の節では行の背景 |
| 子(`Child`) | 中に置かれた箱の節の番号と、置き方。描画順に並び、それぞれ「自分の矩形のうち何個が先に塗られるか」(`after`)を持つ |

ブロックの箱の描画順は「自分の矩形 → フローの中身(フロートは最後)→ 自分が包含ブロックになっている絶対配置・固定配置の箱」。絶対配置の箱は DOM の親ではなく、包含ブロックの箱の子になる(ビューポートが包含ブロックなら根の子)。

**座標はすべて相対。** 矩形は、その節の枠の箱の左上から。子は、親の原点(または親の内容領域の原点)からのずれを `Child` が持つ。節の中には、その箱がどこに置かれたかに依るものを入れない。

| 持つ場所 | 持つもの |
| --- | --- |
| 節(箱自身の性質) | 内容領域の原点(枠線とパディング、セルの `vertical-align` のずれ)、部分木の矩形の数。少数の箱だけが持つもの(`Effects`。別の配列に置き、節は番号で指す): `position: relative` のずれ、`opacity`、レイヤーかどうか(`Stacking`: `z-index` と、重ね合わせコンテキストか)、行の節なら位置指定されたインラインの箱のレイヤー(`InlineLayer`)。どれも、その箱の中身の全体に効く |
| `Child`(置いた側が決めること) | 位置、内容領域に置いたか、固定配置か(`fixed`。部分木の矩形すべてに付く)、位置指定されたインラインの箱の中にあるか(親の節の `InlineLayer` の番号。矩形は `Rect::layer` に同じ番号を持つ)、木の順(下) |

- **木の順**(同じ `z-index` のレイヤーの前後を決める)は、配置を始めたときの箱の通し番号(`Layout::sequence`)。`Child` は「子の配置を始めたときの番号 − 親の配置を始めたときの番号」を持ち、平らにするときに根から足していく。部分木の中の差は、どこに置いても同じになる。
- **レイヤーの番号は木に無い。** 平らにするときに、たどった順に番号を振り、レイヤーの親(いちばん近い外側の重ね合わせコンテキスト)もそのとき決める。矩形は、いちばん近い外側のレイヤーに入る。
- **`::before` / `::after` の仮の番号**(`Origin`)は木に入れない。`area` には最初から元の要素を、文書のテキストの単語には `text` にそのテキストを書く(文書のノードが増えても、木の中身は変わらない)。
- どの要素の箱かは、節には持たない。箱の `area` の矩形がそれを言っている。次の段で要るのは「要素 → その箱の配置結果」の向きで、それは木の外の表が持つ(下)。
- 画像の代わりの灰色の矩形は、箱の中身ではなく箱の上に置く(箱の `position: relative` のずれ、`opacity`、レイヤーが効かない。木にする前からの挙動)。箱とその矩形を 1 つの匿名の節(包み。`Layout::wrap`)に入れて表す。位置指定されたインラインの箱が中のインラインブロックをずらすのも、包みで表す。

**箱の外へ効くもの**は木に入れない。寸法、`auto` のマージンで決まる横の位置、max-content、相殺に加わる上下の余白、ベースライン、箱からはみ出すフロートは、配置結果の値(`layout::Fragment`)が持ち、親はそれを読んで子を置く。`Fragment` は節の番号を持つだけで、矩形を持たない。「ある入力(箱、包含ブロックの幅、強制された寸法、横にあるフロート)に対する `Fragment` と、その箱のために数えた箱の数」が使い回しの単位で、1 回のレイアウトの中では flex の項目について `Layout::items` が持つ(#238。同じ節を 2 つの親から指してよい)。

**木の持ち方。** 節、矩形、子、`Effects`、`InlineLayer` は、それぞれ 1 本の配列に並べ、番号で指す(節ごとの割り当てをしない)。節は箱の配置が終わったときに足すので、子の節は親より前にあり、節の矩形と子はそれぞれ連続している。配置の途中の箱は、置いたものを一時的な列(`Item`)に持ち、終わったときに配列へ移す。測るためだけに配置して捨てた箱の節は、どこからも指されないまま配列に残る(そのレイアウトのあいだだけ。`css-dom-changes` で節の 2 割ほど)。配列は、スレッドごとに 1 組を次のレイアウトに使い回す(`FragmentTree::spare`。1 回ごとに数 MB を確保して返すと、macOS では返したメモリがなかなか戻らない。矩形 約 13 万個分、約 10 MB より大きくなった配列は取っておかない)。

**平らにする**(`FragmentTree::flatten`)。根から描画順にたどり、矩形ごとに、外側の箱のずれを内側から順に足し、`opacity` を内側から順に掛け、レイヤーと `fixed` を付ける。最後にレイヤーで並べ替える(`layout::stack`)。ずれを「根からの和」で先に求めれば矩形あたりの仕事は減るが、足す順が変わって丸めが変わる(木にする前の結果と最後のビットまで同じにするため、内側から足している)。

### レイアウトをまたぐ使い回し

DOM やスタイルが変わったあとのレイアウトは、前のレイアウトから作る(`layout::relayout`)。変わったノードを含まない箱は配置せず、前の配置結果と木の節をそのまま使う。配置し直すのは、変わったノードの箱と、その祖先の箱だけ(#241 の決定、案 B の第 2 段)。[計測](profiling_notes.md#layout-reuse)

**箱の配置が依るもの。** 箱を配置する入口は 1 つ(`Layout::layout_block`)で、その結果は次のものにしか依らない。

| 依るもの | 扱い |
| --- | --- |
| 箱と、その中のノード、それぞれの算出値と生成された内容 | 変わったノード(`Window::stale`)とその祖先に印を付ける(`Memo::dirty`)。印のある箱は前のレイアウトから取らない |
| 引数: 包含ブロックの幅、強制された幅と高さ、セルの中央寄せ(`Forced::center`)、寸法だけを測る配置かどうか | 鍵(`BoxKey`)。数値はビットで比べる。印が無くても、鍵が違えば配置し直す |
| 横に渡っているフロート(`Layout::ambient`) | 鍵に入れない。フロートが渡っている箱は記録もせず、取りもしない(毎回配置する) |
| 箱の通し番号(`Layout::sequence`) | 節は差しか持たないので依らない。取ったときは、その箱のために数えた箱の数だけ番号を進める(`Layout::item` と同じ) |

親から継承する値は、要素ごとの算出値に入っている(変われば、その要素に印が付く)。文書のテキストは親の算出値で配置するが、テキストは箱ではなく、親の箱の中で配置される。ビューポートの寸法は、根の箱と固定配置の箱の引数になる。

**記録**(`layout::Record`)。「鍵 → 配置結果の値(`Fragment`: 寸法、`auto` のマージンで決まる位置、max-content、相殺に加わる上下の余白、ベースライン)、節の番号、数えた箱の数」。1 つの箱に、聞かれた入力の数だけある(flex の項目は、測る配置、幅を決めた配置、stretch の配置の 3 つ)。レイアウトの途中で作った記録は、同じレイアウトの中でも使う(表がセルを測る 2 回と最後の配置で、セルの中身を 1 度しか配置しない)。

**箱の外へ効くもの**は、すべて配置結果の値を通る。だから、印の付いた親は必ず配置し直し、その中で印の無い子の値を読む。

| 外へ効くもの | どう正しく保つか |
| --- | --- |
| 相殺する上下の余白、ベースライン、寸法、`auto` のマージン、max-content | 記録の値。親のフロー、行、flex、grid、表は配置し直されて、この値から子の位置を決める |
| 箱からはみ出すフロート(`Fragment::floats`) | その箱を記録しない(外側のフローの座標に依るため)。中に収まるフロートは箱の中の話で、記録できる |
| 横にあるフロートで短くなる行 | フロートが渡っている箱は取らない(上の表) |
| 絶対配置の箱 | 包含ブロックの箱の子として配置される。包含ブロックは絶対配置の箱の祖先なので、絶対配置の箱が変われば包含ブロックにも印が付く。包含ブロックが配置し直されるとき、印の無い絶対配置の箱は、包含ブロックの寸法から決まる引数が同じなら取る |
| 固定配置の箱 | 根が毎回配置する(引数はビューポートの寸法)。印が無ければ取る。`fixed` は置いた側(`Child`)が持つ |
| `position: relative` / `sticky` のずれ、`opacity`、重なりの順序(`z-index`) | 節の `Effects` にあり、レイヤーの番号と親は平らにするときに決まる。木の順は親からの差 |
| `::before` / `::after`、カウンターの番号、引用符 | 内容はスタイルの段で決まる。前と違えば元の要素に印が付く(上の「変わったノード」)。リストのマーカーは番号を描かない(幅は算出値だけで決まる) |
| `::before` / `::after` の箱の仮の番号(文書のノード数に依る) | 鍵は「元の要素と、どちらの疑似要素か」。木にも入っていない |
| 文書のノードの番号(`area`、`text`) | ノードの番号は増えるだけで、付け替わらない |

使い回さない箱は、したがって次のとおり: 変わったノードを含む箱、引数が前と違う箱、横にフロートが渡っている箱、自分のフロートが外にはみ出す箱、文書のテキストとインラインの箱(箱ではなく、親の行として配置する)。

**節を捨てた記録。** 測るためだけに配置して置かなかった箱(flex の項目の max-content を測る配置、stretch の前の配置、中身に合わせる箱(`fit`)の 1 回目)の節は、木から届かないので持たない。記録は値だけを残す(`Record::DROPPED`)。次にその配置を聞かれたら値だけを返し(多くの場合、また置かれない)、実際に置かれることになったとき(`Fragment::place`)に、記録を取ったときの通し番号に戻してその箱を配置する(`Layout::solid`)。結果は、最初から配置した場合と同じ。

**Window が持つもの**(`Window::retained`)。前のレイアウトの木のうち根から届く部分(ちょうどの大きさの配列に詰め直したもの。`FragmentTree::pack`)と、記録の表(鍵の順に並べた配列)。変わったノードの一覧は `Window::stale`。

- **持つ条件。** 同じ文書の 2 回目以降のレイアウトから持つ(1 回しかレイアウトしない文書、レイアウトを聞かれない文書は持たない。1 回目は記録も取らないので、何も変わらない文書の最初のレイアウトは前と同じ)。2 回目は何も無いところから配置して持ち、3 回目から前のものを使う。スクリーンショットのレイアウト(毎回やり直す)と、`@container` のための 1 回目は持たない。
- **捨てる時。** ナビゲーション(Window ごと)、スタイルを全体計算に戻したとき、変更が記録されていなかったとき、照合(`KASUMI_LAYOUT_CHECK`)が違ったとき。
- **上限。** 木は表示リストの 約 1.4 倍、記録は 1 件 64 バイトで箱 1 つあたり 1〜3 件。合わせて、コンテキストあたり表示リストの 約 2 倍までが増える(100 枚のカードの文書で 0.75 MB、300 コンテキストで 226 MB。実サイトの大きい記事では 1 文書 4.7 MB)([計測](profiling_notes.md#layout-reuse))。節の無い記録は、ほかの記録の 2 倍 + 1,024 件を超えたら、そのレイアウトで使わなかった分を捨てる(幅が変わり続ける箱の記録が溜まらないように)。矩形が 約 13 万個(約 10 MB)を超える文書は持たない(配列を使い回さないのと同じ線)。

**作り方。** 前の木を作業用の配列(スレッドごとの `FragmentTree::spare`)の先頭に写し、その後ろに新しい節を足す(前の節は番号が変わらないので、記録の番号がそのまま使える)。平らにして表示リストを作り、根から届く節だけを新しい配列に詰め直して、記録の番号を付け替える。写すのと詰め直すのは文書の大きさに比例するが、配置に比べて小さい([計測](profiling_notes.md#layout-reuse))。

**未実装、残したこと。**

- 横にフロートが渡っている箱と、フロートが外にはみ出す箱は毎回配置する。フロートを鍵に入れれば取れる。
- 文書全体に比例する仕事が残る: 木を平らにすること、表示リストの索引、木を写して詰め直すこと、根から固定配置の箱を探すこと。変わった部分木の矩形だけを表示リストで差し替えるには、表示リストを並べ替えた結果(`stack`)から部分木の範囲を引けるようにする必要がある。
- 記録を取りながらの全体のレイアウト(文書の 2 回目、根に近いノードが変わったとき)は、測るための配置が多い文書で 約 8% 遅い([計測](profiling_notes.md#layout-reuse))。
- スタイルを全体計算に戻したときは、レイアウトも全体になる。全体計算の前後で算出値を要素ごとに比べれば、変わったノードの一覧は作れる。

### スクロール

**スクロールするのは Document 全体だけ**(#120。#61 の「持たない」を改めた)。ビューポートは Document の上を動く窓で、`Window::scroll` がその左上の位置。

- 動かすのは `scrollTo` / `scrollBy` / `scrollTop` / `scrollIntoView()`、`Engine::scroll_into_view`、ホイールだけで、位置は Document の大きさ(`layout::extent`。固定された箱を除いた矩形の右端・下端と、ビューポートの大きい方)に収める。
- 動いたら、イベントループが次に回るとき `document` に `scroll` イベントを 1 回送る(何回動いても 1 回。`window` までバブルする)。
- URL にフラグメントがあれば、同じ名前の `id` または `a[name]` を探す。見つからなければパーセント符号化を解いて探す。対象を上端に合わせ、空のフラグメントや対象のない `#top` は先頭へ移動する。位置が変わったときの `scroll` は通常のスクロールと同じ経路で送る。
- `position: fixed` の箱とその中身は矩形に `fixed` の印が付いていて、スクロールで動かない。
- `scrollTop` / `scrollHeight` などでスクロールするのはルート要素(`document.scrollingElement`)だけで、ほかの要素の `scrollTop` は常に 0、`scrollHeight` は `clientHeight` と同じ。
- `Engine::scroll_into_view` は `Element.scrollIntoView()` と同じ計算(`Window::scroll_into_view`)。`block`(既定 `start`)と `inline`(既定 `nearest`)は箱を置く位置で、`only_if_necessary` のときは、箱の全体がすでにビューポートに入っていれば何もせず、入っていなければ指定どおりに動かす。固定された箱は動かさない。
- 箱ごとのスクロール(#136)、`behavior: "smooth"`、`position: sticky` は無い。

## 入力

何が起きるか(どの要素に、どのイベントが、どの順で、既定の動作は何か)はエンジンが決める。アダプタは `Engine::pointer` / `keyboard` に、座標とキーの列を渡すだけ。

### ポインタ

`Engine::pointer` が、ポインタの移動・ボタンを押す・離す・ホイールを順に行う。

- **どの要素の上か**は、移動・押下・解放のたびに現在のレイアウトで決める(前のイベントのハンドラが Document を変えているかもしれないため)。ある点を含む最後の(いちばん手前に塗られる)`Rect::area` が、そこにある要素。
- 要素の中心(`Engine::center`)は、その要素(または子孫)の最初の矩形の中心。ブロックなら箱の中心、インラインなら最初の単語の中心になる。仕様は「最初の client rect の中心」なので、複数の単語にまたがるインライン要素では少し左に寄る。
- ポインタの座標は**ビューポートからのもの**(`clientX` / `clientY`。`pageX` / `pageY` はスクロール位置を足したもの)。ただし**ビューポートの外もそのままクリックできる**: 座標がビューポートをはみ出していてもよく、`center` はスクロールせずにその要素の今の位置を返す。エージェントが「スクロールしてからクリック」の往復をしなくて済むようにするため。受け付けないのは、Document の左上より手前の点と、レイアウトされていない要素(`display: none` など)だけ。
- イベントはプレリュードの `__kasumi.pointerDown` / `pointerUp` が発火する: `pointerdown` → `mousedown` →(フォーカスの移動)→ `pointerup` → `mouseup` → `click`。`click` は、押した要素と離した要素に共通するいちばん近い祖先に届く。順序と中身は Chromium で確かめたもの(`tests/bidi/input.test.ts`)。無効なフォーム部品でも `pointerdown` / `pointerup` は届く。
- **既定の動作**は `dispatchEvent` の中にある(DOM の activation behavior)。ユーザーのクリックでも、スクリプトの `element.click()` でも同じに働く: チェックボックスとラジオボタンの切り替え(`input` と `change` の発火、`preventDefault` での巻き戻し)、`label` から部品へのクリックの転送、リンクのナビゲーション、フォームの送信。
- **リンク**は、ホスト操作 `navigate` が Window に行き先を書き残し、イベントループが次の周回でナビゲーションを始める。`target` が別の BrowsingContext を指すリンクは、まだ何もしない(#154)。
- **フォーカス**は `Window::focused` にあり、`focus()` / `blur()`、`document.activeElement`、a11y ツリーの `focused` がこれを見る。Chromium と同じく、要素にフォーカスがあるときも `RootWebArea` は `focused` のまま。
- **モーダルの `dialog` の外**は、フォーカスを取れず(`isFocusable`)、Tab でも回らない。ポインタがそこに当たったときは、`::backdrop` に当たったものとして `dialog` を相手にする(`aimed`。最前面の層が無いあいだの代わり。#253)。Chromium と同じく、押された `dialog` はフォーカスを取る(Tab では止まらない)。
- 読み込み時の `autofocus` は `load` のハンドラが終わったところで一度処理する。すでにフォーカスがあるときや URL のフラグメントが要素を指すときは移さない。文書順に、表示されていてフォーカスできる最初の候補へ、通常のフォーカス移動と同じ手順で移す。
- **ホイール**(`PointerAction::Wheel`、#121)は、ビューポートの点にある要素に `wheel` イベント(`WheelEvent`、`deltaMode` はピクセル)を送り、キャンセルされなければ Document を `deltaX` / `deltaY` だけスクロールする。ポインタの位置は変わらない。`window`・`document`・ルート要素・`body` の `wheel` / `touchstart` / `touchmove` のリスナーは既定で passive(`preventDefault()` が効かない)で、`{ passive: false }` を付けたものと、ほかの要素のリスナーだけがスクロールを止められる。動きは 1 回で済ませる。
- 移動先の要素が変わると、ポインタとマウスの順に `out`、`leave`、`over`、`enter` を送り、最後に `pointermove`、`mousemove` を送る。何もレイアウトされていない点は、Chromium と同じくルート要素の上とみなす。`leave` と `enter` は共通の祖先を除いた経路にだけ送る。移動先と主ボタンの押下先を `css::State` に含め、要素と祖先で `:hover` / `:active` の変化に応じて必要なスタイルとレイアウトを更新する。
- 要素にイベントを送る際は、祖先を Rust から一括で取得して伝播経路を作る。出入りの判定に使う経路とは別に、イベントごとに取得する。先のリスナーが DOM を変更すれば、次のイベントの伝播経路に反映される。
- 右ボタンを押すと `contextmenu`、右または中ボタンを離すと `auxclick` が届く。主ボタンで同じ要素を続けてクリックすると `detail` が増え、2 回目の `click` のあとに `dblclick` を送る。連続とみなす目安は前の解放から次の押下まで 500 ms 未満、座標の差が各軸 2 CSS px 以内。

### キーボード

`Engine::keyboard` が、キーを押す・離すを順に行う。キーは DOM の `key` と `code` で渡す。

- イベントはプレリュードの `__kasumi.keyDown` / `keyUp` が、フォーカスのある要素(無ければ `body`)に発火する。順序と中身は Chromium で記録したもの(`tests/bidi/keyboard.test.ts`): 文字を打つキーは `keydown` → `keypress` → `beforeinput` → `input` → `keyup`。`keydown` か `keypress` を取り消すと文字は入らず、`beforeinput` を取り消すと `input` が起きない。
- **入力のあとにフレームを 1 つ出す**(`produceFrame`)。描画は見られるときにしかしないので、`requestAnimationFrame` のコールバックはふだん 1 秒に 1 回しか走らない。ただし、キーとマウスの入力を 1 つ配るたびに、待っているコールバックをまとめて 1 回走らせる(描画するブラウザで、入力から 16 ms 以内にフレームが来るのと同じ)。フォーカスのある iframe の Window にも同じことをする。1 つのコマンドで続けて送った入力にも、1 つずつフレームが付く。Chromium では近すぎる入力が同じフレームに入ることがあるが、kasumi では決まって別になる。利用者の操作を「1 フレームに 1 回の変更」にまとめるページ(表計算のセルの移動など)で、続けて送ったキーが 1 回分に潰れないため。
- **文字の入力**は、`input`(テキスト系の type)と `textarea` が対象。値はホスト操作で直接書き換える(要素の `value` プロパティを通さない)ので、React のように `value` プロパティを差し替えて変化を見張るフレームワークでも、入力が変化として見える。
- **選択範囲**は部品ごとに値の中の位置で持つ(`selectionStart` / `selectionEnd` / `setSelectionRange` / `select`)。クリックでフォーカスしたときはカレットが末尾、Tab で入ったときは全選択。Backspace、Delete、左右の矢印、Home、End が効く。Shift と左右の矢印・Home・End で始点を固定して選択範囲を伸縮する。Ctrl / Cmd と A・C・X・V で全選択・コピー・切り取り・貼り付けを行う。クリップボードは入力時に渡されたプレーンテキストだけを扱う。IME の変換はまだ無い。
- **`change`** は、打ち込んだ後にフォーカスが外れるとき(`blur` の前)と、Enter のときに発火する。
- **Tab** は、`tabindex` が正のものを先に、残りを文書順に回る。無効な部品、`tabindex` が負のもの、表示されていないもの(`display: none` など。ホスト操作 `rendered`)は飛ばす。最後の次は Document の外(`body`)に出て、その次で先頭に戻る。起点は、最後にフォーカスかクリックされた要素。
- **Enter**: 1 行の欄では、フォームの送信ボタンがあればそれをクリックし、無くて欄が 1 つだけならフォームを送信する。`textarea` では改行。ボタンとリンクではクリック。
- **Escape**: `keydown` が取り消されなければ、いちばん上のモーダルの `dialog` に閉じるよう求める(`cancel` イベント、取り消されなければ閉じて `close` イベント)。モーダルでない `dialog` は閉じない。
- **スペース**: キーを離したときに、ボタンをクリックし、チェックボックスとラジオボタンを切り替える。
- **`contenteditable`**(編集ホスト)では、同じ順でイベントを起こし、`beforeinput` が取り消されなければエンジンが文書を書き換える(`editContent`)。持つのは素のテキストの編集だけ: 文字の挿入(選択範囲があれば置き換え)、Backspace / Delete の 1 文字、Enter での段落分け(`insertParagraph`。ブロックの外のテキストは `div` に入る)、Shift+Enter と `plaintext-only` の改行(`insertLineBreak`)、左右の矢印と Home / End。つぶれてしまう空白を `&nbsp;` と交互に置くこと、空になったブロックに `br` を残すことまで、Chromium の結果に合わせてある(`tests/bidi/contenteditable.test.ts` が記録)。キャレットは文書の `Selection`。`beforeinput` には `getTargetRanges()` が付く。書式、`execCommand`、ブロックの結合は持たない(#152 の仮決定。残りは #212)。エディタのライブラリの多くは `beforeinput` か `keypress` を取り消して自分で書き換えるので、この範囲で動く。
- **iframe の中のフォーカス**: iframe の文書の要素がフォーカスを取ると、外の文書では iframe 要素がフォーカスを持つ(`__kasumi.frameFocused`。iframe 自身に `focus` イベントは起きない)。キーは、フォーカスが iframe にあればその文書の `keyDown` / `keyUp` に渡す(ホスト操作 `frameWindow` で手が届く同一オリジンの iframe)。a11y ツリーでは、iframe がフォーカスを持つ間、外の文書の `RootWebArea` にも iframe にも `focused` を付けない(Chromium と同じ)。 iframe がフォーカスを得たとき・失ったときは、中の Window に `focus` / `blur` を送る(`__kasumi.windowFocused`)。失うときは、Chromium と同じく、中でフォーカスを持っていた要素もフォーカスを失う。中の文書の `hasFocus()` は、iframe がフォーカスを持つ間だけ真。押されている修飾キーはタブに 1 組で、外の文書が持つ状態をキーと一緒に中へ渡す(中で押して外で離しても、中で押しっぱなしにならない)。
- 記号キーの `keyCode` は 0 のまま(英数字、スペース、制御キーだけ正しい)。`select` 要素のキー操作はまだ無い(#149)。

## 自作するものと借りるもの

「フルスクラッチ」の境界(#2 の決定)。エンジン本体と、その土台(圧縮の展開、文字コード、画像のデコード、Unicode データ)は自作する。TLS と JavaScriptCore は OS のものを借りる。`kasumi-engine` 以下に外部クレートは無い(上の層の 2 つは [protocol.md](protocol.md) の「外部クレート」)。

- 圧縮の展開: 自作(「圧縮の展開」)。
- 文字コード: 読むのは UTF-8 だけ。Shift_JIS、EUC-JP、windows-1252 などの変換表は持たず、`encoding_rs` などのクレートも入れない。UTF-8 以外が宣言された Document も UTF-8 として読み、読めないバイトは U+FFFD にする。宣言(BOM、`Content-Type` の `charset`、`meta` の先読み)は `net/encoding.rs` がブラウザと同じ手順で判定し、UTF-8 以外なら標準エラーに `kasumi: warning: …` を出す。判定とデコードは分けてあるので、表を足すときはデコードだけを差し替える。困るサイトが出たら、そのとき必要な表だけ足すかを改めて判断する。
- Unicode データ: クレートは入れない。今は Rust の標準ライブラリで足りている。IDNA は必要になってから(#37)。必要になった箇所だけ、簡易規則か小さな表を自作する。
- 画像のデコード(#15、後回し): PNG と JPEG だけ自作する。PNG は自作の inflate を使う。JPEG は、縮小してぼかして比べるだけなので、粗い解像度だけ取り出す軽い実装でよい。WebP と AVIF は対応せず、`Accept` ヘッダーでも名乗らない。どの形式でも寸法だけは読み、レイアウトに反映する。
- JavaScriptCore のリンクは `crates/kasumi-js/build.rs` が決める。macOS / iOS はシステムのフレームワーク、Linux は `pkg-config` で `javascriptcoregtk-4.1`。macOS のフレームワークは、`com.apple.security.cs.allow-jit` の entitlement を付けて署名したバイナリでしか JIT を使わないので、ビルドのあとに署名する(`tools/sign-macos.sh`。[計測](profiling_notes.md#jit))。それ以外(Android など)は `KASUMI_JSC_LIB_DIR` で自前ビルドを指す。

外部クレートを足したくなったら、release バイナリの増分を添えて `needs-human` の issue にする。

## あるべき形と現状の差

設計として決めてあるが、コードがまだそうなっていないもの。機能の不足(未対応の API など)は [features.md](features.md) にあり、ここには書かない。

| あるべき形 | 現状 |
| --- | --- |
| user context が cookie の `Jar` と `WebStorage` を持ち、BrowsingContext はどれか 1 つに属する | user context の型が無く、どちらも `Runtime` に 1 つ(#157) |
| エージェント向けの機能(スナップショット、ref での操作、落ち着くまで待つ)は `Engine` のメソッド | スナップショット(`Engine::snapshot`)はある。ref での操作と待つことは未実装(#176、#177) |
| 要素を探す(セレクタ、テキスト、ロールと名前)のは `Engine` のメソッド | ロールと名前で探す口(`__kasumi.accessible`)だけがエンジンにあり、ほかはアダプタのヘルパーが探す(#200) |
| エンジンスレッドは複数。BrowsingContext はどれか 1 本に属する | 1 本だけ(#52) |
| 応答を待たせる処理(入力のあいだの待ち時間など)はイベントループのタイマーで待つ | `pause` はアダプタのスレッドが待つ(#201) |
| DOM が変わったとき、レイアウトも変わった部分だけやり直す(「DOM の変更とスタイルの部分計算」の「レイアウト」の 3 と 4) | 箱に届く変更では、変わったノードを含む箱とその祖先だけを配置し直す(「レイアウトをまたぐ使い回し」)。残っているのは: 横にフロートが渡っている箱とフロートが外にはみ出す箱は毎回配置する、木を平らにして表示リストと索引を作る仕事と木を詰め直す仕事は文書の大きさに比例する、スタイルを全体計算に戻したときはレイアウトも全体になる(#241) |
