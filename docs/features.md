# 機能一覧

kasumi が**何を持つブラウザか**を決める文書。「何を作れば完成か」の範囲と、いまどこまで出来ているかを 1 か所に書く。

- 範囲(行があるかないか、対象外かどうか)を変えるのは人間の判断。エージェントは範囲を勝手に広げない。足りないと思ったら issue に書いて `needs-human`。
- 状態(記号と issue 番号)は、**issue を閉じるたび・作るたびに、同じコミットで更新する**(`AGENTS.md` の「進め方」)。書いてある番号は開いている issue だけで、実装して閉じたら番号を消す。
- ここに書くのは「何が」「どこまで」。仕組みと経緯は、エンジンの外が [protocol.md](protocol.md)、エンジンの中が [engine.md](engine.md)。食い違ったらコードが正で、両方を直す。

最終更新: 2027-01-02

## 立ち位置

kasumi は、AI エージェントが大量のページを同時に読んで操作するためのブラウザ。人間が見る画面は作らない。

**目指しているのは、エージェントにとって読みやすく操作しやすいやり取り**: アクセシビリティツリーから余計なものを削ぎ、要素に ref を振ったスナップショットを渡し、ref で操作を受ける(Browser Use や Playwright MCP がしていること)。それをブラウザの外側の道具としてではなく、ブラウザ自身の機能として持つ。

- **Chromium 互換のアクセシビリティツリーは、目的ではなく土台。** 独自の木を作ると何が正解か分からなくなるので、「Chromium が返す木」を正解に決めた。エージェント向けのスナップショットは、この木から作る。
- **WebDriver BiDi も、目的ではなく今の入口。** テストと既存のクライアントのために持つ。エージェントとは、BiDi を通さないプロトコル(MCP、標準化が進むエージェント向けのプロトコル)でも話せるようにする。エンジンはプロトコルを知らないので、アダプタを足すだけで済む形にしてある。
- **エージェントに見えないものには、見られる瞬間まで何も使わない。** 画像はスクリーンショットを撮られるときまで取得しない。レイアウトは、位置が要るときまで計算しない。iframe は、触られるまで読み込まない。

| | kasumi | [Lightpanda](https://github.com/lightpanda-io/browser) | [Servo](https://servo.org/) |
| --- | --- | --- | --- |
| 誰のためか | AI エージェント | AI エージェント、スクレイピング | 人間(アプリへの組み込み) |
| 正しさの基準 | **Chromium の実挙動**(ゴールデンとの一致) | Web 標準(WPT) | Web 標準(WPT) |
| アクセシビリティツリー | **Chromium と同じ木**(ロール名、名前、状態が完全一致することをテストする) | 独自の意味ツリー、Markdown | 実装中(スクリーンリーダー向け) |
| 見た目 | レイアウトして、ぼんやりした画面を返す(文字は帯) | エージェント向けの簡易レイアウト | ピクセルまで正確に描く(GPU) |
| 並列 | **1 プロセス・1 セッションで 300 コンテキスト**、ページを開いて 1 つ約 1 MB | 100 ページを順に開いて最大 123 MB と公表 | 公表なし(Speedometer の実行中で平均約 1 GB と公表) |
| 中身 | Rust で自作。JavaScriptCore と TLS は OS のものを借りる | Zig。V8、libcurl、html5ever を同梱 | Rust。SpiderMonkey、WebRender |
| バイナリ | 約 1.7 MB(JavaScriptCore と TLS は OS のものを動的リンク) | V8 を同梱 | SpiderMonkey と描画エンジンを同梱 |
| プロトコル | WebDriver BiDi(エージェント向けのアダプタを足していく) | CDP、WebDriver BiDi、MCP | WebDriver |
| ライセンス | MIT | AGPL-3.0 | MPL-2.0 |

他のものの欄は、2026-12 時点の各プロジェクトの公開情報による。

差別化の要点は 3 つで、機能の取捨はすべてここから決める。

1. **Chromium と同じ木から作る、エージェント向けのスナップショット。** 土台の木は Chromium と同じロール名・同じ名前・同じ状態で、一致をテストしている。その上に、ref を振って削いだスナップショット(Playwright の ARIA スナップショットと同じ形)と ref での操作を、ブラウザ自身が持つ(ref での操作はこれから作る。#176)。Chromium 向けに書かれたエージェントのプロンプトが、そのまま動く。
2. **300 コンテキストを 1 プロセスで。** コンテキストあたりのメモリを機能と同じ重みで扱う。使われない機能は、使われるまでメモリを取らない。
3. **小さく、組み込める。** バイナリは MB 単位。CLI にも Android(JNI)にも入る。そのために JS エンジンと TLS は OS のものを借り、残りは自作する。

## 範囲を決める原則

機能を足すか迷ったときは、上から順に当てはめる。

1. **アクセシビリティツリーに現れるものは、Chromium と完全に一致させる。** ロール、名前、値、状態と、それを変える操作。ここは妥協しない。
2. **エージェントの操作は、人間の操作と同じ道を通す。** クリックやキー入力は、Chromium と同じ順序のイベントと既定の動作を起こす。スクリプトから値を書き換える近道を、操作の代わりにしない。
3. **見られるまで、やらない。** エージェントがふだん読むのはスナップショットで、画面ではない。スナップショットに現れないもの(画像の中身、位置と大きさ、色)のための取得と計算は、それが要る要求(スクリーンショット、座標での操作、スクリプトからのレイアウトの参照)が来たときに初めて行う。
4. **見た目は「どこに、何が、どのくらいの濃さであるか」まで。** 1280x1024 を 320x256 に縮めてぼかした絵で比べて合えばよい。文字の形、フォント、グラデーション、影の細部、変形は追わない。
5. **時間で変わる見た目は、行き着いた先だけを見せる。** アニメーションとトランジションは途中を描かない。ただし、ページがその完了を待っているもの(`transitionend` など)は、待ちが終わるようにする。
6. **普通のサイトが起動時に必ず触る API は持つ。機能を確かめてから使う API は、持たないなら正直に「無い」と見せる。** 中身の無い見せかけの実装を置いて、ページを誤った道に進ませない。
7. **機能はエンジンに置き、プロトコルはアダプタにする。** 今の入口は標準の WebDriver BiDi で、標準に無いものは `kasumi:` の拡張にする。エージェント向けの機能(スナップショット、ref での操作、待つこと)は BiDi の層に書かず、エンジンのメソッドにして、どのアダプタからも同じに使えるようにする。
8. **コンテキストあたりのメモリと、他のコンテキストを止めないことを、機能と引き換えにしない。** 60fps のための仕組み(レイヤー合成、アニメーションのための差分レイアウト)は作らない。DOM が変わったときにスタイルとレイアウトを変わった部分だけやり直すことは、エージェントの待ち時間を減らすために入れる(#241)。

## 記号

| 記号 | 意味 |
| --- | --- |
| ✅ | 対応。Chromium との一致をテストしている |
| 🟡 | 一部対応。足りない点を「メモ」に書く |
| ⬜ | 未対応。範囲には入っている。メモに issue 番号がある |
| ❓ | 範囲に入れるか、どう扱うかが未決定(`needs-human`) |
| ➖ | 対象外。作らない |

## 優先順位

上の段ほど先にやる。段の中の順番は決めていない。次に何をやるかは人間が決める(この表はそのための材料)。

| 段 | ねらい | issue |
| --- | --- | --- |
| 1. 開ける | 普通のサイトが、壊れずに最後まで読み込まれる。ここが無いと何も始まらない | #20(ES modules)、#22、#28、#129(Shadow DOM)、#190、#206、#148、#124、#50、#101 ❓、#102 ❓、#123 ❓、#140 ❓、#141 ❓、#147 ❓ |
| 2. 読める | エージェントが、少ないトークンで正しくページを読める | #191・#192・#193・#194(スナップショットの残り)、#196、#177(落ち着くまで待つ)、#53、#180 ❓(本文の取り出し)、#85 ❓、#86、#54 |
| 3. 操作できる | エージェントが、利用者と同じことを ref でできる | #176(ref で操作)、#149(`select`)、#253(`dialog` の最前面の層)、#255(`popover`)、#256(`details`)、#132 ❓(トランジションの完了)、#145、#150、#154、#159、#160、#67、#136、#212(`contenteditable` の残り)、#153 ❓、#170、#171、#172、#189、#215、#40、#41 |
| 4. 多数を、状態を持って | 300 コンテキストを別々のログインで、止まらずに動かす | #157(ユーザーコンテキスト)、#169、#125(HTTP キャッシュ)、#52、#35、#126、#31、#32 |
| 5. つなぐ | BiDi 以外の入口と、組み込み | #178(MCP)、#181 ❓(WebMCP)、#33、#3 ❓、#168 ❓ |
| 6. 見た目 | スクリーンショットを撮られたときの絵を Chromium に近づける。スナップショットには現れないので後回し | #179 ❓(見られるまで読み込まない)、#15(画像)、#137、#138、#133 ❓、#131、#130、#135、#108、#173、#182、#97、#64、#161 ❓ |
| 7. 既存のクライアント | Playwright や Puppeteer が BiDi でそのまま繋がる。エージェントとは別の入口を作るので急がない | #167、#163、#164、#165、#166、#162、#34、#39、#46 |

段を決めた考え方:

- **スナップショットに現れるものが先、絵にしか現れないものが後。** 画像、グラデーション、`transform`、表や flex の細かい寸法は、スナップショットを変えない。
- **読めないと操作できない。** スクリプトが途中で止まるサイト(ES modules、無い API)では、操作の機能がいくらあっても使えない。
- **操作の結果を左右するものは、見た目の機能でも「操作できる」の段に置く。** トランジションの完了を待つページ(#132)、切り抜かれて見えない部分をクリックしないこと(#67)。
- **既存の BiDi クライアントとの互換は、エージェント向けの入口より後。** BiDi はテストの入口として十分に動いている。

## エージェントとのやり取り

kasumi が本当に作りたい部分。どの行もエンジンの機能として持ち、BiDi(`kasumi:` 拡張)とほかのアダプタから同じに使う。

| 機能 | 状態 | メモ |
| --- | --- | --- |
| Chromium と同じアクセシビリティツリー(土台) | ✅ | 「6. アクセシビリティツリー」。`kasumi:accessibility.getTree` |
| ツリーのロールと名前で要素を探す | ✅ | `browsingContext.locateNodes` の `accessibility` |
| ref を振って削いだスナップショット | 🟡 | `kasumi:agent.snapshot`。名前の参照先を取得ごとに索引化。Playwright の ARIA スナップショット(AI モード)と同じ形で、150 ページ中 133 ページが Playwright と一致。残り: 中に書かれている名前の扱い #254、読み込んでいない画像の箱 #191、SVG と MathML の箱 #192、表の CSS などの箱 #193、iframe の中身 #194 |
| ref で操作する(クリック、入力、選択、ホバー) | ⬜ | #176 |
| 操作のあと、落ち着くまで待って、変わったところを返す | ⬜ | #177。今は BiDi の `load` まで。`network.*` のイベントは #53 |
| 本文をテキスト / Markdown で取り出す | ❓ | #180 |
| ぼんやりした画面(スクリーンショット) | ✅ | 「5. 描画とスクリーンショット」。撮られたときだけレイアウトして描く |
| 見られるまで読み込まない(画像など) | ❓ | #179。今は画像を取得していない(灰色の箱)。iframe の遅延は ✅ |
| MCP サーバー | ⬜ | #178 |
| 標準化されるエージェント向けのプロトコル、WebMCP | ❓ | #181。固まったらアダプタを足す |

## 1. 読み込みとネットワーク

| 機能 | 状態 | メモ |
| --- | --- | --- |
| `http:` / `https:` の取得(HTTP/1.1、keep-alive、chunked) | ✅ | TLS は Linux(OpenSSL)と macOS / iOS(Network.framework)。Android は #33 |
| 証明書の検証、`acceptInsecureCerts` | ✅ | |
| リダイレクト(301 / 302 / 303 / 307 / 308) | ✅ | 20 回まで |
| 圧縮の展開(gzip、deflate) | ✅ | 重ねた符号化にも対応。Brotli と zstd は名乗らない(困るサイトが出たら Brotli を足す) |
| 文字コードの判定 | 🟡 | 判定はするが、読むのは UTF-8 だけ。Shift_JIS、EUC-JP などを読むかは #123 ❓ |
| cookie(`Set-Cookie`、`SameSite`、Public Suffix List) | ✅ | partitioned cookie は対象外 |
| `Sec-Fetch-*`、`Origin`、`Referer` | ✅ | |
| ノンブロッキング I/O、1 ホスト 6 接続、アイドル接続の切断 | ✅ | |
| URL(WHATWG URL) | 🟡 | IDNA、IPv6、認証情報つきの URL(#124) |
| 画像の取得とデコード(PNG、JPEG) | ⬜ | #15。**スクリーンショットを撮られるときだけ取得する**(ふだんは取得しない。ページへの答え方は #179 ❓)。WebP と AVIF は対象外 |
| HTTP キャッシュ | ⬜ | #125。300 コンテキストが同じスクリプトを取り直さないためのもの |
| HTTP 認証(Basic)、プロキシ | 🟡 | HTTP プロキシと HTTPS の `CONNECT` に対応。認証は #126 |
| クライアント証明書 | ⬜ | #31 |
| WebSocket(ページから使うもの) | ⬜ | #50 |
| Server-Sent Events(`EventSource`) | ✅ | UTF-8 の行を届いた分から処理し、切断後は `retry` と `Last-Event-ID` を使って再接続する |
| HTTP/2、HTTP/3 | ➖ | HTTP/1.1 で足りる。HTTP/2 を強制するサイトが問題になったら見直す |
| Service Worker、プッシュ通知、バックグラウンド同期 | ➖ | |
| ダウンロード、`file:` のページ | ➖ | |

## 2. HTML

| 機能 | 状態 | メモ |
| --- | --- | --- |
| トークナイザ、文字参照、省略されたタグ、入れ子の誤りの回復 | ✅ | Chromium の DOM との一致で確かめる(`bun tools/dom-diff.ts`) |
| フォスターペアレンティング、`select`、`template` | ✅ | |
| インラインの SVG / MathML(名前空間) | ✅ | |
| `innerHTML` / `outerHTML` / `insertAdjacentHTML`(フラグメントのパースと直列化) | ✅ | |
| `document.write` | 🟡 | パース中だけ。呼び出しの最中にはパースされない(#102 ❓) |
| `frameset` | ⬜ | #64 |
| `DOMParser`、`XMLSerializer`、`isSecureContext` | ✅ | `DOMParser` は `text/html` だけ(XML 系の型は `NotSupportedError`。XML のパーサは持たない)。`isSecureContext` は https とこのマシン(仮判断で行を足した) |
| 宣言的 Shadow DOM(`<template shadowrootmode>`) | ⬜ | #129 |
| XML / XHTML の文書 | ➖ | |

## 3. CSS

算出するのは、a11y とレイアウトが使うプロパティだけ。

| 機能 | 状態 | メモ |
| --- | --- | --- |
| カスケード(オリジン、重要度、`@layer`、詳細度、順序)、継承、UA スタイルシート | ✅ | 解析済みの規則と索引を文書内で再利用し、一致した宣言を要素ごとに一度だけ並べる。[計測](profiling_notes.md#css)。シートが足されたり書き換わったりしても、テキストが変わっていないシートは解析し直さない([計測](profiling_notes.md#sheet-changes))。DOM が変わったときは、変わった要素と、それに依存しうる要素だけを計算し直す([計測](profiling_notes.md#partial-style)。`@container` や `:valid` を使う文書などは全体)。スタイルシートに規則が足されたとき(`insertRule`、`style` 要素の追加、あとから届いた外部シート)は、足された規則に一致する要素だけを計算し直す([計測](profiling_notes.md#style-fallbacks)。規則が減ったときは全体)。レイアウトは、変更が箱に届かないとき(文書に繋がっていないノードや箱を持たない場所の変更、レイアウトが読まない属性、色だけの変更)は前の結果を使う([計測](profiling_notes.md#kept-layout))。箱に届く変更では、変わったノードを含む箱とその祖先だけを配置し直し、ほかの箱は前の配置結果(フラグメントの木。[計測](profiling_notes.md#fragment-tree))の部分木をそのまま使う([計測](profiling_notes.md#layout-reuse))。残り: 横にフロートが渡っている箱は毎回配置する、木を平らにして表示リストを作る仕事は文書の大きさに比例する、スタイルを全体計算に戻したときはレイアウトも全体(#241) |
| セレクタ(結合子、属性、構造の疑似クラス、`:is()` / `:where()` / `:not()` / `:has()`) | ✅ | 祖先条件による[照合数の回帰テストと計測](profiling_notes.md#css) |
| 状態の疑似クラス(`:checked` / `:disabled` / `:focus` / `:focus-visible` / `:focus-within` / `:target`) | ✅ | 依存する規則がなければ入力状態の変化だけでは再計算しない。[計測](profiling_notes.md#css)。色だけが変わる場合は対象の部分木に再計算を限定できる。[クリックの計測](profiling_notes.md#click) |
| `:hover` / `:active` | ✅ | ポインタが指す要素、主ボタンを押した要素と、それぞれの祖先 |
| カスタムプロパティ(`var()`) | 🟡 | `@property`、`getPropertyValue("--x")`(#130) |
| `@media` | ✅ | 環境は固定: 1280x1024、1 dppx、ライト、ホバーなし、動きの抑制なし |
| `@supports` | 🟡 | 他のエンジンのプレフィックスだけを非対応とみなす近似 |
| `@container` | 🟡 | 幅と高さの条件だけ。`style()`、`cqw` などは無い。#97 は速度 |
| `@import`、入れ子 | ✅ | |
| 生成内容(`::before` / `::after` / `::marker`、カウンタ、引用符) | 🟡 | `@counter-style` は対象外 |
| 値: 長さの単位、`calc()` | 🟡 | px / em / rem / % / vw / vh / pt など。`calc()`、`min()` / `max()` / `clamp()`(#131) |
| フォント(大きさ、太さ、`font` の一括指定、`line-height`) | ✅ | 書体は総称(serif / sans-serif / monospace)の違いだけを見る |
| `@font-face`、Web フォント | ➖ | 文字をグリフとして描かないので読まない。`document.fonts` は「8. DOM」 |
| トランジションとアニメーション(`transition`、`animation`、`@keyframes`) | ❓ | #132。原則 5 のとおり、途中を描かずに行き着いた先を見せ、`transitionend` / `animationend` だけを起こす案 |
| `transform` | ❓ | #133。平行移動(`translate`)だけを位置に反映する案。回転・拡大・3D は対象外 |
| `filter`、`backdrop-filter`、`mask`、`clip-path`、ブレンド | ➖ | |
| 印刷用(`@page`、`@media print`) | ➖ | |
| スクリプトからのスタイルシート(`document.styleSheets`、`CSSStyleSheet`、`adoptedStyleSheets`) | ✅ | `insertRule` / `deleteRule`、規則の `style` と `selectorText` の書き換え、`new CSSStyleSheet()` と `replaceSync`、`disabled`。規則の `cssText` は書かれたままの値で返す(ブラウザの正規化した形ではない)。Shadow DOM の `adoptedStyleSheets` は #129。末尾への `insertRule` は足した規則だけをエンジンに渡し、既存の規則を作り直さない([計測](profiling_notes.md#cssom-rules))。規則を足し続けたページの RSS の増え方は #249。CSSOM で変えた `style` 要素のテキストを書き換えても、スクリプトがシートを読むまで前の規則が残る(#259) |

## 4. レイアウト

目的は 2 つ: ぼんやりした画面と、クリックの当たり判定。ピクセルの一致は追わない。

| 機能 | 状態 | メモ |
| --- | --- | --- |
| ブロックとインライン(余白の相殺、折り返し、`white-space`、`vertical-align`) | 🟡 | `line-height: normal` の行の高さの丸め(16px で 18.4px、Chromium は 18px。#182) |
| float、`clear` | 🟡 | 簡易版。別々の箱に入ったフロートも、同じ側に並ぶ |
| 位置指定(`relative` / `absolute` / `fixed`)、`z-index` と重なりの順序 | 🟡 | 絶対配置で、`left` と `right` から伸びた幅に `min-width` / `max-width` が効かない。中身で決まる高さでは、パーセントの `min-height` / `max-height` が 0 になる(#243)。stretch で配置し直した flex の項目が、同じ `z-index` の後ろの兄弟より上に重なる(#251) |
| `position: sticky` | 🟡 | `relative` として扱う。スクロールしても張り付かない(#173) |
| flex | 🟡 | 縦方向の `flex-shrink` / `flex-basis`(#108) |
| grid | 🟡 | `subgrid`、`auto` の列の縮小は無い。`masonry` は対象外 |
| 表(自動レイアウト、`border-collapse`、`colspan` / `rowspan`) | ✅ | セルの背景と枠は最終配置で作る。`table-layout: fixed`(#135) |
| フォーム部品の既定の寸法 | ✅ | |
| 文字の幅 | ✅ | 文字種ごとの平均字幅(Chromium の実測)。フォントファイルは読まない |
| 行の折り返しの規則 | 🟡 | 空白で折る、日本語は文字間で折る。禁則や UAX 14 は対象外 |
| `overflow` による切り抜き | 🟡 | `hidden` / `clip` で切り落とされた部分はクリックの対象にならない。塗るほうの切り抜きと、`auto` / `scroll` の扱いは #67 |
| スクロール(ビューポートの移動) | ✅ | `scrollTo` / `scrollBy` / `scrollTop` / `scrollIntoView` / ホイール、`scroll` イベント。`position: fixed` はビューポートに付く。ビューポートの外も、スクロールせずにクリックできる。スムーズスクロールは無い(すぐ動く) |
| 要素の中のスクロール(`overflow: auto` の箱) | ⬜ | #136(#67 のあと) |
| 多段組(`columns`)、縦書き(`writing-mode`)、右から左(`direction`) | ➖ | 困るサイトが出たら見直す |
| 差分レイアウト、レイヤー合成 | ➖ | 必要なときに全体を計算する |

## 5. 描画とスクリーンショット

| 機能 | 状態 | メモ |
| --- | --- | --- |
| 背景色、枠線、`border-radius`、`opacity`、`box-shadow`、下線 | ✅ | 近似 |
| 文字 | ✅ | グリフではなく、x ハイトの帯として塗る |
| PNG の出力、範囲の指定(ビューポート / 文書 / 矩形 / 要素) | ✅ | |
| 画像(`img`、`background-image`) | ⬜ | #15。撮るときに取得する(#179 ❓)。`display: block` の `img` が固有の寸法にならない(#244) |
| グラデーション | ⬜ | #137。代表色 1 色で塗る案 |
| インラインの SVG | ⬜ | #15 と一緒に。大きさだけをレイアウトに反映し、中身は描かない |
| iframe の中身 | ⬜ | #138。今は空白 |
| Canvas 2D | 🟡 | 描かない。`getContext("2d")` は、呼び出しを受け取って捨てるコンテキストを返す(canvas に描くアプリを起動させるため)。状態は読み返せ、`measureText` はレイアウトと同じ字幅の近似で答える。読み出したピクセルは透明。`Path2D`、`ImageData` あり。スクリーンショットに絵は出ない。`toDataURL` / `toBlob`、`OffscreenCanvas`、WebGL は無い |
| WebGL / WebGPU | ➖ | #46 は「オプションの外付け」の検討で、本体には入れない |
| 動画と音声の再生 | ➖ | 要素の大きさと a11y のロールだけ |
| GPU、60fps、PDF の出力 | ➖ | |

## 6. アクセシビリティツリー

Chromium の `Accessibility.getFullAXTree` を、決まった正規化([golden.md](golden.md))に通したものと完全に一致させる。規則は [chromium-a11y.md](chromium-a11y.md)。

| 機能 | 状態 | メモ |
| --- | --- | --- |
| セマンティック要素のロール(ランドマーク、見出し、リスト、表、画像、リンク) | ✅ | |
| CSS の表(`display: table` など)のロール(`LayoutTable` / `LayoutTableRow` / `LayoutTableCell`) | ✅ | |
| フォーム部品のロール・名前・値・状態(`input` の各 type、`select`、`textarea`、検証) | ✅ | |
| ARIA のロールと属性(`role`、`aria-*` の状態と関係、`aria-owns`) | ✅ | |
| アクセシブルネームの計算(AccName) | 🟡 | `title` だけを持つ paragraph に名前を付け、generic の名前は落としてしまう(#209) |
| `display` / `visibility` / `hidden` / `aria-hidden` の反映 | ✅ | |
| 生成内容、テキストの行と空白の扱い | ✅ | |
| フォーカスの状態 | ✅ | `label` が包む見えない入力は #196 |
| `details` / `dialog`、MathML、SVG、`canvas`、iframe | 🟡 | モーダルの `dialog` が開いている間は、その外側をツリーから除く(`dialog` に `modal` が付く)。iframe の中身は子コンテキストのツリー。並んだ iframe や canvas の間の空白が `StaticText " "` として出る(#210) |
| メディア要素のコントロール、SVG の `use` | ⬜ | #86 |
| `haspopup` / `current` / 説明(`description`)/ `activedescendant` | ❓ | #85。ゴールデンの形式の変更 |
| `inert`、`popover`、`contenteditable` | ✅ | 不活性な部分木と閉じたポップオーバーを除外し、編集可能な要素の状態を返す(編集できる要素は中身が値になり、テキストボックスは複数行) |
| Shadow DOM をまたぐツリー、スロット | ⬜ | #129 |
| `aria-live` の通知(変化のイベント) | ➖ | ツリーを取り直せば分かる。canvas に描くアプリ(表計算、文書エディタ)の中身は、選んでいるセルや行が普通の部品(名前ボックス、数式バー)と `aria-live` の文として DOM に出るので、ツリーを取り直して読む。エンジンは canvas の中身を読む仕組みを足さない(仮決定) |
| OS のアクセシビリティ API、スクリーンリーダーとの接続 | ➖ | |

## 7. スクリプトの実行

| 機能 | 状態 | メモ |
| --- | --- | --- |
| クラシックスクリプト(インライン、外部、`defer`、`async`、スクリプトが挿入したもの) | ✅ | |
| ES modules(`type="module"`、`import`、動的 `import()`、`modulepreload`) | ⬜ | #20。Vite の SPA(#22)と Next.js の App Router(#28)の前提 |
| イベントループ(タスク、マイクロタスク、Promise) | 🟡 | 利用者の操作などから届くイベントで、リスナーの間にマイクロタスクが走らない(#190) |
| タイマー(`setTimeout` / `setInterval` / `requestAnimationFrame`) | ✅ | 実時間。`requestAnimationFrame` は 1 秒に 1 回と、入力の直後。注目していない文書ではタイマーを 1 秒に 1 回に間引き、アニメーションフレームは保留する。別の Window に掛けたタイマーの順が、混んでいるとまれに入れ替わる(#217) |
| `requestIdleCallback`、`MessageChannel`、`queueMicrotask`、`structuredClone`、`reportError` | ✅ | `MessageChannel` は同じ realm 内の非同期通信に対応。ポート自体の転送は未対応。`structuredClone` は一般的な JS の値と ArrayBuffer の転送に対応。空き時間の処理は `cancelIdleCallback` で取り消せる |
| 例外の報告(`error` イベント、`unhandledrejection`、スタックトレース) | 🟡 | 外部・インラインの `Error.stack` に URL・行・桁が出る。スクリプト要素・イベントリスナー・タイマーが投げた例外と `reportError` は、Window に `error` を送る。`unhandledrejection` は #208。BiDi への通知は #166 |
| `console` | 🟡 | 標準エラーに出す。BiDi の `log.entryAdded` は「13. BiDi」 |
| Web Workers(`Worker`、`SharedWorker`) | 🟡 | `Worker`(専用ワーカー)は、同じエンジンスレッドの別 realm で動く(並列ではない)。#140 ❓ の仮決めで、確定は人間の判断。`importScripts`、転送、module ワーカーは #207。`SharedWorker` は作らない |
| WebAssembly | ❓ | #141。JavaScriptCore が持っていればそのまま見える。Linux では同期の API は動くが、`WebAssembly.instantiate` の Promise が解決しない。ほかの OS は確かめていない |
| `eval`、`new Function`、`Intl`、最新の ECMAScript | ✅ | JavaScriptCore に従う(OS のバージョンで差が出うる。#3 ❓) |

## 8. DOM と Web API

| 機能 | 状態 | メモ |
| --- | --- | --- |
| ノードの木の操作(`Node` / `Element` / `Document` / `DocumentFragment` / `Text` / `Comment`) | ✅ | `compareDocumentPosition`、`getElementsByName`、`relList` に対応 |
| 属性の名前空間(`setAttributeNS` / `getAttributeNS` / `hasAttributeNS` / `removeAttributeNS`、`attributes` の `namespaceURI`) | ✅ | |
| `CharacterData` の `insertData` / `deleteData` / `replaceData` / `appendData` / `substringData` | ✅ | |
| `document.execCommand` / `queryCommandSupported` など | 🟡 | 関数はあるが、どのコマンドもサポートしないと答える(書式の編集は持たない。#212) |
| `window.focus()`、別の Window の文書のノードにまたがる `Range` | ✅ | 同一オリジンの iframe との間 |
| `new Text()` などのコンストラクタ、`elementFromPoint`、切り離された文書の `isConnected` | ⬜ | #213 |
| `a` / `area` の URL を分解するプロパティ(`protocol`、`host`、`hostname`、`port`、`pathname`、`search`、`hash`、`origin`、`username`、`password`)、`toString()` | ✅ | `href` が無い・解析できないときは空文字列(`protocol` は `":"`) |
| `HTMLMediaElement`(`play()` / `pause()` など) | ➖ | いったん対応しない。`video` / `audio` の `play()` / `pause()` / `load()` は、呼ぶと `NotSupportedError`(「kasumi はメディアの再生を実装していない」)を投げる。何もしないスタブを入れると、`play()` の例外で止まっていた広告のスクリプトが最後まで動き、広告の多いページで 1 フローが約 1.6 倍遅くなった([計測](profiling_notes.md#media-stub))。広告や計測のスクリプトをどう扱うかを決めてから見直す |
| `meta` 要素のプロパティ(`name`、`content`、`httpEquiv`)、`String(node)` がインターフェース名を返すこと | ✅ | |
| 属性ノード(`Attr`、`getAttributeNode`、`setAttributeNode`、`removeAttributeNode`、`createAttribute`、`attributes` の `NamedNodeMap`) | ✅ | Google のエディタが `getAttributeNode("tabindex").specified` を読む |
| 検索(`querySelector(All)`、`getElementBy*`、`closest`、`matches`) | ✅ | |
| ライブなコレクション(`NodeList` / `HTMLCollection`) | ✅ | |
| `classList`、`dataset`、`style`、反映属性、要素ごとのインターフェース | 🟡 | URL を映す属性(`img.src` など)は、`about:blank` のように解決できない文書で読むと例外になる(#267)。使われたときに作る。`new Image()` あり(画像は取得しない)。`document.implementation` が作る文書は、表示されない文書(スクリプトは走らず、何も読み込まない)。`adoptNode` / `importNode` あり |
| イベント(`addEventListener`、伝播、`CustomEvent`、`on*` 属性) | ✅ | キーボード・マウス・ポインタの `getModifierState` に対応。`passive` オプションあり(`window`・`document`・ルート要素・`body` の `wheel` / `touchstart` / `touchmove` は既定で passive)。スタイルシートの `link` は HTML、動的挿入、`href` / `rel` の変更で `load` / `error` を送る |
| `MutationObserver` | ✅ | 読み込み中にパーサが追加したノードも通知する |
| `IntersectionObserver`、`ResizeObserver` | ✅ | 監視している対象がある文書だけ、変わったときにレイアウトして調べる |
| レイアウトの参照(`getBoundingClientRect`、`offset*`、`getComputedStyle`) | ✅ | `getComputedStyle` は算出しているプロパティだけ。`innerText` は表示に応じた空白と改行を返す |
| フォームの API(`value`、`checked`、`select` の状態、`FormData`、`requestSubmit`) | ✅ | `validity`、`checkValidity` / `reportValidity`、`setCustomValidity`、送信前の検証と `invalid` イベント。`:valid` / `:invalid` / `:required` / `:optional` にも対応 |
| `fetch`(CORS、ストリーミング)、`Headers` / `Request` / `Response`、`AbortController` | ✅ | |
| `XMLHttpRequest` | 🟡 | 同期と `responseXML` は無い |
| Streams | ✅ | `ReadableStream` / `WritableStream` / `TransformStream`、`pipeTo` / `pipeThrough`、UTF-8 の `TextEncoderStream` / `TextDecoderStream` |
| `URL` / `URLSearchParams`、`TextEncoder` / `TextDecoder`、`Blob` / `File` | ✅ | `TextDecoder` は UTF-8 だけ |
| `btoa` / `atob`、`performance.mark` など | ✅ | `now`、`mark`、`measure`、`getEntriesByName`、`clearMarks`、`clearMeasures` |
| `location`、`history` | ✅ | 「10. ナビゲーションと履歴」 |
| `navigator`、`screen`、`matchMedia`、`innerWidth` など | 🟡 | 固定値。User-Agent は、その OS の Chromium の(削減された)文字列の末尾に `kasumi/<版>` を足したもの。User-Agent Client Hints は、`navigator.userAgentData` と、求められなくても送る 3 つのヘッダ(`Sec-CH-UA` / `-Mobile` / `-Platform`)。`Accept-CH` で求められたヒントのヘッダは #206。`matchMedia` の変化の通知は無い(環境が変わらないため) |
| `document.cookie` | ✅ | |
| `localStorage` / `sessionStorage` | ✅ | 「11. ストレージと状態」 |
| Shadow DOM(`attachShadow`、スロット)、カスタム要素(`customElements`) | 🟡 | カスタム要素はある(`define` / `get` / `getName` / `whenDefined` / `upgrade`、`connectedCallback` / `disconnectedCallback` / `attributeChangedCallback`、パーサ・`createElement`・`new`・マークアップの挿入での昇格)。Shadow DOM、`extends`、`ElementInternals`、`adoptedCallback`、`:defined` は #129 |
| `Range`、`Selection`、`TreeWalker` / `NodeIterator` | ✅ | 選択は文書に 1 つで、スクリプトから作る・読む。テキスト入力欄の中をキーで選ぶこともできる。一部だけ範囲に入ったテキストの箱は、字幅が同じとみなして行の箱を按分する |
| `window` の名前付きアクセス | ✅ | `id` と一部の要素の `name` で引ける。重複はライブな `HTMLCollection`。子フレームの Window は #159 |
| `dialog` の `showModal()`、`popover`、`details` の開閉 | 🟡 | `dialog` はある: `show()` / `showModal()` / `close()` / `requestClose()`、`returnValue`、`beforetoggle` / `toggle` / `cancel` / `close` イベント、`method="dialog"` のフォーム、フォーカスの移動と復帰、Escape、モーダルの外を操作できなくすること。最前面の層での表示(中央寄せ、`::backdrop`、`:modal`)と `closedby` / `commandfor` は #253。`popover` は #255、`details` は #256 |
| `alert` / `confirm` / `prompt` | ⬜ | #145。BiDi の `browsingContext.userPromptOpened` / `handleUserPrompt` と一緒に |
| `crypto.getRandomValues` / `randomUUID` | ✅ | OS の乱数を使う。`randomUUID` は HTTPS とローカルの信頼できる URL で利用できる |
| `crypto.subtle`、IndexedDB、Cache API | ❓ | #147。ログインや状態管理で使うサイトがある。自作すると大きい |
| `document.fonts`、`navigator.connection`、View Transitions、Web Animations(`animate()`) | ➖ | 機能を確かめてから使われる API。持たない(原則 6)。必須にするサイトが出たら見直す |
| ノードとラッパーの解放 | ❓ | #101。長く開いたページのメモリ |
| 位置情報、通知、クリップボード、カメラとマイク、Bluetooth / USB、決済、全画面 | ➖ | 権限を尋ねられたら拒否として答える(#148) |
| WebRTC、Web Audio、WebXR、ゲームパッド | ➖ | |

## 9. 入力と操作

| 機能 | 状態 | メモ |
| --- | --- | --- |
| クリック(`pointerdown` → `click` の列、当たり判定、既定の動作) | ✅ | ビューポートの外もクリックできる。`pointer-events: none` の要素は通り抜ける |
| チェックボックス、ラジオボタン、`label`、リンク、ボタン | ✅ | |
| キー入力(イベントの列、文字の入力、カレット、Backspace / Delete / 矢印) | 🟡 | 記号キーの `keyCode` は 0。キーやマウスの入力のたびに、描画フレームを 1 つ出す(待っている `requestAnimationFrame` が走る) |
| フォーカスと Tab の移動 | ✅ | 読み込み時の `autofocus` に対応 |
| Enter / スペースの既定の動作、暗黙のフォーム送信 | 🟡 | 一部の暗黙の送信が無い |
| `select` の操作(クリックで開く、キーで選ぶ) | ⬜ | #149。今はスクリプトで選ぶしかない |
| ポインタの移動、ホバー、右・中クリック、ダブルクリック | ✅ | 要素の出入り、`contextmenu`、`auxclick`、`dblclick`。イベントごとに伝播経路を一括取得する |
| ホイール | ✅ | `wheel` イベントを送り、キャンセルされなければ文書をスクロールする。ビューポートの外の点でも受け付ける(クリックと同じ) |
| ファイルの選択(`input.setFiles`) | ⬜ | #150 |
| 範囲選択、コピーと貼り付け | ✅ | テキスト入力欄の Shift + 左右、Ctrl / Cmd + A・C・X・V。プレーンテキストをセッション内で共有 |
| `contenteditable` への入力 | 🟡 | `beforeinput` → 文字の挿入・削除、Enter での段落分け → `input`(仮決定: 書式と `execCommand` は持たない)。`contentEditable` / `isContentEditable`。ブロックの結合、上下の矢印、単語単位の操作は #212 |
| ドラッグ&ドロップ | ❓ | #153 |
| IME の変換、タッチ、ペン | ➖ | 文字は確定した形で入れる。タッチは Android の組み込みで必要になったら見直す |

## 10. ナビゲーションと履歴

| 機能 | 状態 | メモ |
| --- | --- | --- |
| リンク、`location` への代入、`location.replace` | ✅ | |
| フォームの送信(GET / POST、3 つの符号化、`formaction` など) | 🟡 | ファイル(#150)と `target`(#154)は無い |
| セッション履歴(`pushState` / `replaceState`、`popstate`、`hashchange`、戻る・進む・再読み込み) | ✅ | 戻る・進むは取り直す(bfcache は持たない) |
| フラグメントへの移動、`:target` | ✅ | 初回の表示・リンク・`location.hash` で対象へスクロール。戻る・進むときは履歴ごとの `history.scrollRestoration` に従う |
| `target="_blank"`、`window.open` | ⬜ | #154。新しいコンテキストを作って `contextCreated` を送る |
| `<meta http-equiv="refresh">` | ✅ | 読み込み後、指定秒数で再読み込みまたは別 URL へ遷移 |
| `pageshow` / `pagehide` / `beforeunload` / `visibilitychange` | ✅ | 文書を入れ替えるときに通知。`persisted` は常に false |
| Navigation API(`window.navigation`) | ➖ | 機能を確かめてから使われる(原則 6) |
| bfcache、プリレンダリング、Speculation Rules | ➖ | |

## 11. ストレージと状態

| 機能 | 状態 | メモ |
| --- | --- | --- |
| cookie の入れ物(エンジンに 1 つ、動いている間だけ) | ✅ | |
| Web Storage | ✅ | メモリ上だけ。エンジンが動いている間のもの |
| ユーザーコンテキスト(cookie とストレージを分けた入れ物) | ⬜ | #157。300 コンテキストを別々のログインで使うための前提 |
| 状態の保存と復元(cookie とストレージを書き出す・読み込む) | ✅ | `storage.getCookies` / `setCookie` と `script.evaluate` で別プロセスにログイン状態と `localStorage` を復元 |
| ディスクへの永続化 | ➖ | 状態はクライアントが持つ |

## 12. フレーム

| 機能 | 状態 | メモ |
| --- | --- | --- |
| iframe を子コンテキストにする(中身は必要になるまで読み込まない) | ✅ | |
| `srcdoc` | ✅ | |
| 親と子のスクリプトのやり取り(`contentWindow`、`postMessage`、`parent` / `top`) | 🟡 | 同じオリジンの iframe は `contentWindow` / `contentDocument`、子からの `parent` / `top` / `frameElement` で互いのオブジェクトに触れる。残り(#159): 別オリジンの窓(`postMessage` だけが見える形)、Window 間の `postMessage`、`frames[i]`、ナビゲーションをまたいで同じ `contentWindow` を保つこと |
| 親の座標でのクリックを iframe の中に届ける、iframe の大きさでのレイアウト | 🟡 | タブに送ったキー入力は、iframe の中でフォーカスを持つ要素に届く(スクリプトから手が届く同一オリジンの iframe)。クリックと大きさは #138 |
| iframe 要素の `load` イベント | ⬜ | #160 |
| `iframe.sandbox`(トークンの読み書きと `supports`) | 🟡 | 属性は読み書きできる。制限そのもの(スクリプトの禁止など)は掛けない。掛けるかどうかは #161 ❓ |
| `sandbox`、Permissions Policy、CSP | ❓ | #161。守る相手(人間の利用者)がいないので、持たない案 |

## 13. WebDriver BiDi

細かい挙動(エラーコード、Chromium との違い)は [protocol.md](protocol.md) の各節。

| モジュール | コマンド・イベント | 状態 | メモ |
| --- | --- | --- | --- |
| `session` | `status` / `new` / `end` / `subscribe` / `unsubscribe` | ✅ | capability は `acceptInsecureCerts` と `proxy` を解釈する |
| `browser` | `close` | ✅ | |
| `browser` | `createUserContext` / `getUserContexts` / `removeUserContext` | ⬜ | #157 |
| `browsingContext` | `create` / `close` / `getTree` | ✅ | |
| `browsingContext` | `navigate` / `reload` / `traverseHistory` | ✅ | `http:` / `https:` / `about:blank`。`wait` は仕様どおり。BiDi 接続は `TCP_NODELAY` を使う |
| `browsingContext` | `captureScreenshot` | ✅ | 常に PNG |
| `browsingContext` | `locateNodes` | 🟡 | `css` / `accessibility` / `innerText`。`xpath` と `context` は `unsupported operation` |
| `browsingContext` | `setViewport` | ⬜ | #162。1280x1024 固定。モバイル向けの表示を見るための前提 |
| `browsingContext` | `handleUserPrompt`、`userPromptOpened` / `userPromptClosed` | ⬜ | #145 |
| `browsingContext` | `activate`、`print` | ➖ | |
| `browsingContext` | イベント: `contextCreated` / `contextDestroyed` / `navigationStarted` / `navigationCommitted` / `fragmentNavigated` / `historyUpdated` / `navigationFailed` / `navigationAborted` / `domContentLoaded` / `load` | ✅ | |
| `script` | `evaluate` / `callFunction` / `disown` / `getRealms` | ✅ | `awaitPromise`、RemoteValue / LocalValue。サンドボックスは無い。macOS で、コンテキストを閉じたときに待ちが終わるテストが落ちる(#246) |
| `script` | `addPreloadScript` / `removePreloadScript` | ⬜ | #163。Playwright や Puppeteer が起動時に使う |
| `script` | イベント: `realmCreated` / `realmDestroyed` / `message` | ⬜ | #164 |
| `input` | `performActions` / `releaseActions` | ✅ | マウスの移動とボタン、ホイール、キーボード、`scrollIntoView` |
| `input` | `setFiles` | ⬜ | #150 |
| `storage` | `getCookies` / `setCookie` / `deleteCookies` | ✅ | |
| `network` | イベント: `beforeRequestSent` / `responseStarted` / `responseCompleted` / `fetchError` | ⬜ | #53。クライアントの「通信が落ち着くまで待つ」の前提 |
| `network` | 横取り(`addIntercept`、`continueRequest`、`provideResponse`)、`setExtraHeaders` | ⬜ | #165 |
| `network` | 認証(`authRequired`、`continueWithAuth`) | ⬜ | #126 |
| `log` | `entryAdded`(`console` と例外) | ⬜ | #166 |
| `emulation` | 位置情報、ロケール、タイムゾーン、画面の向き | ➖ | 必要になったら見直す |
| `webExtension` | | ➖ | |
| `kasumi:accessibility` | `getTree` | ✅ | `{ context }` → `{ root: AXNode }` |
| WebAuthn(仮想認証器) | | ⬜ | #32 |

Playwright や Puppeteer など既存のクライアントからそのまま繋げることは、まだ確かめていない(#167)。#34 は逆向きで、同じテストを Chromium に対して走らせる。

## 14. 並列・軽さ・組み込み

| 機能 | 状態 | メモ |
| --- | --- | --- |
| 1 セッションで 300 コンテキスト | ✅ | `bun tools/many-contexts.ts`。[メモリと処理時間](profiling_notes.md#複数タブ) |
| コンテキスト間で JavaScriptCore の VM を共有、使われない API の遅延生成 | ✅ | 空のコンテキストで約 0.4 MB。Fetch 関連は初回利用時に解析。[空タブから最初のスナップショットまでの計測](profiling_notes.md#first-snapshot) |
| 遅いサーバーを待つコンテキストが他を止めない | ✅ | |
| 重いスクリプトを動かすコンテキストが他を止めない(エンジンスレッドの複数化) | ⬜ | #52 |
| 注目していない文書のタイマーの間引き | ✅ | `MessageChannel` のメッセージと通信の応答は間引かない |
| バイナリサイズ・メモリ・起動時間を CI で記録する、予算を決める | ⬜ | #35 |
| nightly ビルド(Linux gnu / musl、macOS) | ✅ | [install.md](install.md)。macOS のバイナリは JavaScriptCore の JIT のために署名してある([計測](profiling_notes.md#jit)) |
| インプロセス API、C ABI、JNI(Android) | ⬜ | #33。JavaScriptCore の入手は #3 ❓ |
| Windows | ❓ | #168。JavaScriptCore の入手が要る |

## サイト単位のゴール

要素技術を束ねて、実際の使い方が通ることを確かめる。フィクスチャとシナリオテスト(`tests/scenarios/`)で持つ。

| ゴール | 状態 | issue |
| --- | --- | --- |
| 静的なページを読む | ✅ | `fixtures/hello-static` ほか |
| ポータルのトップからニュースの記事へ進んで画面を取る | 🟡 | #40 |
| 天気予報のページで雨雲の動きを追う | 🟡 | #41 |
| カンファレンスのプロポーザル一覧を読む | 🟡 | #54 |
| Next.js(Pages Router)の記事サイトで検索して、記事を 2 つ読む | ✅ | `fixtures/next-pages-router`。実サイト(zenn.dev)でも、検索して記事を 2 つ読めることを確かめた |
| React(Vite)の SPA を操作する | ⬜ | #22(#20 が前提) |
| Next.js(App Router)のサイトを操作する | ⬜ | #28 |
| ログインが要るサイトに入り、状態を保ったまま操作する | ⬜ | #169 |
| 検索フォームに入力して、結果の一覧から選んで進む(サーバー側で描画するサイト) | ⬜ | #170 |
| モーダル、ドロップダウン、タブなど、開閉する部品を操作する | ⬜ | #171 |
| 無限スクロールや「もっと見る」で続きを読む | ⬜ | #172 |
| canvas に描く表計算や文書のエディタ(Google スプレッドシート / ドキュメント風)で、中身を読んで編集する | 🟡 | 実物の Google スプレッドシートとドキュメントで、セルや行を読んで書き込み、保存されることを確かめた。`fixtures/canvas-sheet` の image だけ通らない(canvas は描かない。#189)。書式も付けられる: ショートカット(太字、見出し、箇条書き)と、メニューの検索(Alt+/)からの実行(塗りつぶし、文字色、行の固定、罫線、表の挿入)を実物で確認した。サイドパネルとダイアログも使える: プルダウン(データの入力規則)、条件付き書式(条件の選択、規則の削除)、表の挿入とセルへの入力、リンクの挿入を実物で確認した。まれに保存されないセッションがある(#215) |

## 更新のしかた

この一覧に書いてある issue 番号は、**開いている issue だけ**。番号がある行は「まだやることがある」、番号が無い行は「対応済みか、対象外」と読める。

- **足りない点には必ず issue がある。** 🟡 / ⬜ / ❓ の行は、足りない点ごとに issue 番号をメモに書く。issue が無い不足を見つけたら、先に issue を作ってから番号を書く(「未起票」のまま残さない)。
- **issue を閉じるとき**: 同じコミットで、その番号をこの一覧から消し(「優先順位」の表からも)、行の記号を閉じたあとの状態に直す(不足が残っていなければ ✅)。残した不足があれば、新しい issue を作ってその番号を書く。冒頭の「最終更新」を直す。
- **issue を作るとき**: 該当する行のメモに番号を書き、「優先順位」の表のどれかの段にも入れる。行が無ければ、範囲を広げることになるので `needs-human`。
- **❓ の行**: 人間が決めたら、✅ / ⬜ / ➖ のどれかに変えて決定の issue の番号を消し、決めた内容を [protocol.md](protocol.md) か [engine.md](engine.md) に書く。実装が要るなら、実装の issue の番号を書く。
- **➖ を外したくなったら**: `needs-human`。困っているサイトと、バイナリとコンテキストあたりのメモリの増分を添える。
- 行は「利用者から見た機能」の粒度で書く。実装の細部や経緯は [protocol.md](protocol.md) か [engine.md](engine.md) に書き、ここには書かない。

確かめ方: 一覧にある番号がすべて開いていること。

```sh
grep -o '#[0-9]\+' docs/features.md | sort -u | tr -d '#' | while read n; do
  gh api "repos/YusukeIwaki/kasumi/issues/$n" --jq 'select(.state != "open") | "#\(.number) is \(.state)"'
done
```
