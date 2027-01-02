# Chromium の a11y ツリーについて分かったこと

仕様(HTML-AAM, ARIA, AccName)からは読み取れず、ゴールデンや Chromium での実験から分かった規則。実装は `crates/kasumi-engine/src/a11y/`。新しく分かったことはここに足す。

## ノードが出るかどうか

- `p` は、**直下にインラインの内容が並んでいるブロック**のときだけ `paragraph` になる。空の `p`、ブロックの子を持つ `p`、`display: inline` の `p` は出ない(中身だけが出る)。空かどうかに高さは関係ない(`height` や padding を付けた空の `p` も出ない)が、空の `span` でも要素の子があれば出る。スクリプトが足した空の `p` も同じ。見出しと `blockquote` は空でも出る(`fixtures/a11y-empty-blocks`)。`display: inline-block` の `p` は出る。`display: flex` の `p` は出ない。
- `tbody` は出ない(行が `table` の直下に並ぶ)。ただし **`id` を持つ `tbody` は `rowgroup` として出る**。`thead` と `tfoot` は常に `rowgroup`。
- `alt=""` の `img` は出ない。`alt` 属性が無い `img` は名前なしの `image` として出る。
- 名前の無い `section` と `role="region"` はランドマークにならない。名前の無い `form` は `form` として出る。
- `visibility: hidden` の要素は出ないが、子孫が `visible` に戻していればその部分は出る。
- チェックボックスやラジオボタンに結び付いた `label` は、**ラベル自身もその中のテキストも出ない**(コントロールの名前と重複するため)。テキスト入力などに結び付いた `label` は `LabelText` として出る。
- インラインブロックの箱(ボタン、入力欄など)や `svg` に隣り合う**空白だけのテキスト**は出ない。リンクや画像(`img`)に隣り合う空白は `StaticText " "` として出る。
- インラインの `svg` は、中に出すものが無ければ名前なしの `image`、あれば `SvgRoot`(`role` があればそのロール)。中で出るのは `text` の文字(`StaticText`)と `foreignObject` の中の HTML だけで、図形、`title`、`desc`、`text` の外の文字は出ない。
- MathML は要素ごとにロールを持つ(下の「MathML」)。式の中の文字は、トークン要素(`mi` `mo` `mn` `mtext` `ms`)の中のものだけが出る。それ以外の要素の直下の文字と HTML の要素は出ない。
- `math` に隣り合う空白だけのテキストは、`svg` と同じく出ない。
- `hidden` 属性は HTML の要素にだけ効く(UA スタイルシートが HTML 名前空間のものなので)。`<mi hidden>` は出る。
- インラインの `svg` の中では、`role` か名前(`aria-label` / `aria-labelledby` / 子の `title`)を持つものが出る: 図形は `graphics-symbol`、`image` は `image`、`g` と入れ子の `svg` は `group`。`href` を持つ `a` は `link`。`text` は中のテキストノードごとに `StaticText`。`defs` の中の `text` も出て、`use` は参照先をもう一度出す。`role="presentation"` の `svg` は中身ごと出ない。`svg` 自身の名前も子の `title` から付く。
- `canvas` は `Canvas`。中の代替コンテンツは子として出る(箱が無いので、ボタンに隣り合う空白も出る)。
- `video` は、再生できないとき `Video "Unable to play media."` に `disabled` が付き、`aria-label` や代替コンテンツは出ない。kasumi はメディアを再生しないので常にこの形。`controls` の無い `audio` は `display: none`。
- `aria-owns` で指された要素は、元の場所から消えて、持ち主の最後の子になる(並びは属性に書いた順)。自分の子を指しても最後に回る。隠れている要素、存在しない id、`input` に付けた `aria-owns` は無視される。持ち主が複数あるときや循環するときの結果は Chromium でも安定しないので、フィクスチャに入れていない。
- `br` は `LineBreak`、行ボックスは `InlineTextBox` になるが、どちらも正規化で落としている。

## ロール

- `header` / `footer` は、`article` `aside` `main` `nav` `section` の中では `sectionheader` / `sectionfooter`。外では `banner` / `contentinfo`。
- `aside` は `complementary`。ただし `article` `aside` `nav` `section` の中(間に `div` などを挟んでも同じ)では、名前(`aria-label` など。`title` でもよい)があるときだけで、無ければ `generic`。`main` の中では名前が無くても `complementary` だが、その `main` がさらに `article` などの中にあれば `generic`。
- `th` は、`scope` があればそれに従う。無ければ、`thead` の中か、行のセルがすべて `th` なら `columnheader`、それ以外は `rowheader`。
- `caption` `thead` `tfoot` `th` などを持たない表は**レイアウト用の表**とみなされ、`LayoutTable` / `LayoutTableRow` / `LayoutTableCell` になる。`aria-label` を付けても変わらない。それらが無くても、セルの半数以上に枠線があるか、表と違う背景色が付いていればデータ用の表になる(セルが 1 つだけの表を除く)。
- `display: list-item` の要素は、タグに関係なく `listitem` になる。
- リストマーカーは、持ち主が `listitem` のときだけ `ListMarker`。`role` で別のロールになった `li` では、同じ文字列が `StaticText` として出る。
- `select` は `combobox` > `MenuListPopup` > `option`。`multiple` か `size` が 2 以上なら `listbox` > `option`。`optgroup` は `label` を名前にした `group` として `option` を包み、`select` の中の `hr` は `separator` になる。
- モーダルの `dialog`(`showModal()`)が開いている間、ツリーにあるのはいちばん上の `dialog` とその中身だけ。外側は `dialog` の祖先も含めて無視され、`dialog` は `RootWebArea` の直下に来て `modal` が付く。モーダルが重なっているときは、下の `dialog` も外側として消える。`show()` で開いたものは元の位置に出て、`modal` は付かない(`fixtures/html-dialog`)。
- `details` は `group`、`summary` は `DisclosureTriangle`(開いていれば `expanded`)。`address` も `group`。
- `dl` / `dt` / `dd` は `DescriptionList` / `term` / `definition`。`figcaption` は `Figcaption`、`abbr` は `Abbr`、`legend` は `Legend`。
- `textarea` の中の文字は、行ごとに 1 つの `StaticText` になる(空の行は出ない)。`value` は改行を含む全体。
- 内容から作る名前の中にコントロールがあると、その値が名前に入る: テキスト入力は値(空なら placeholder)、password は文字数ぶんの `•`、`textarea` は中の文字、range は値。チェックボックスは何も足さない。`fieldset` の名前は、`legend` の末尾がコントロールのとき、その前の空白を残す(`group "Empty "`)。
- 無効な `fieldset` でも、最初の `legend`(直接の子)の中のコントロールは `disabled` にならない。2 つ目以降の `legend` や、`div` に包まれた `legend` の中は無効。
- `display: table` / `inline-table` の箱は、ほかにロールを持たない要素(`div`、`span`)なら `LayoutTable` になる。`aria-label` はその名前になる。`ul` や `nav`、`role` 属性つきの要素は元のロールのまま。中の `display: table-row` は `LayoutTableRow`、その中の `display: table-cell` は内容を名前にした `LayoutTableCell`。作者が書いた箱だけが出る: 行の箱が無くセルが表の箱の直下にあるときは、行もセルも出ない(リンクならリンクのまま)。表の箱の外の `table-row` / `table-cell`、`table-caption`、`table-row-group` も出ない(`fixtures/layout-table` の `css-tables`)。
- `b` `i` `small` `span` `pre` は `generic`。
- `s` は `deletion`。

## 名前

- `label` が結び付いたコントロール(`for` でも、包んでいても)は、**`label` に文字が無くても、そこで名前の計算が終わる**。`placeholder` にも `title` にも、ボタンなら中身のテキストにも落ちず、名前は空になる。アイコン(`svg`)だけの `label` を付けた検索欄がこれに当たる。複数の `label` のどれかに文字があれば、それが名前(`fixtures/a11y-forms` の `empty-labels`)。
- 属性から来る名前(`alt`、`title`、`aria-label`、`placeholder`、送信ボタンの `value`、SVG の `title`)は、空白(スペース、タブ、改行)の並びが 1 つのスペースになる。ノーブレークスペースはそのまま。前後の空白は切り落とされず、それぞれ 1 つのスペースになる(`"  a  "` → `" a "`)。空白だけの `alt` は `"  "`(スペース 2 つ)。ボタンの中の `StaticText` は元の空白のまま(`fixtures/a11y-semantics` の `image-names`)。

## MathML

- `math` は `MathMLMath`。`mi` `mo` `mn` `mtext` `ms` は `MathMLIdentifier` `MathMLOperator` `MathMLNumber` `MathMLText` `MathMLStringLiteral`。`mfrac` `msub` `msup` `msubsup` `msqrt` `mroot` `munder` `mover` `munderover` `mmultiscripts` `mtable` `mtr` `mtd` は、それぞれ `MathMLFraction` `MathMLSub` `MathMLSup` `MathMLSubSup` `MathMLSquareRoot` `MathMLRoot` `MathMLUnder` `MathMLOver` `MathMLUnderOver` `MathMLMultiscripts` `MathMLTable` `MathMLTableRow` `MathMLTableCell`。`mprescripts` は `MathMLPrescriptDelimiter`、`none` は `MathMLNoneScript`。
- `mrow` `mstyle` `mpadded` `merror` `maction` `semantics` `annotation-xml` は `MathMLRow`。`maction` と `semantics` は最初の子だけが出る。`semantics` の外に置かれた `annotation-xml` は、中の HTML が出ないので空の `MathMLRow` になる。
- `menclose` `mfenced` と未知の要素はノードにならず、MathML の子だけが出る。`mspace` と `mphantom` は何も出ない。
- 1 文字だけの `mi` は数式用の斜体の文字になる(`x` → `𝑥`、`h` → `ℎ`、`α` → `𝛼`)。前後に空白があると(`<mi> z </mi>`)変換されない。`mathvariant="normal"` で止まり、それ以外の `mathvariant`(`bold` など)は無視されて斜体のまま。`mi` 以外(`mn` `mo` `mtext`)の 1 文字は変換されない。
- トークン要素の中の文字は、テキストノードごとに前後の空白が取り除かれる(`<mtext>text <b>bold</b></mtext>` は `text` と `bold`)。
- `math` の名前になるのは `aria-label` だけで、`alttext` は名前にならない。`role` があればそのロールになる(`<mi role="button">B</mi>` は `button "𝐵"`)。

## 生成内容と文字の変換

- `::before` / `::after` の `content` は、要素の最初 / 最後の子の `StaticText` として出る。連続する文字列と `attr()` は 1 つの `StaticText` にまとまり、`counter()` は別の `StaticText` になる。`url()` は名前なしの `image`。
- `content: "★" / "star"` のように代替テキストがあれば、それだけが出る。代替テキストが空なら何も出ない。
- 生成された文字も普通の文字と同じように空白がまとめられる(行頭の空白は消える)。ただし、空白だけの文字列(`counter(c) " "` の `" "` など)は、行のどこにあっても空白 2 つの `StaticText "  "` になる。`white-space: pre` でも、文字列の中の改行(`\a`)は空白として出る。
- `display: block` の疑似要素を持つ `p` は、ブロックの子を持つので `paragraph` にならない。
- 要素が `visibility: hidden` でも、疑似要素が `visible` なら文字は出る。
- `img` `input` `br` などの置換要素は疑似要素を持たない。
- `::marker` の `content` は `ListMarker` の名前になる。
- 内容から作る名前(ボタン、リンク、見出し、セル、`aria-labelledby` の参照先)には生成された文字が含まれる。ただし `counter()` / `counters()` の文字は名前に入らない(`h2::before { content: counter(c) ". " }` の見出しの名前は `". 見出し"`)。引用符は入る。
- カウンタの値が書式で表せないとき(roman や alpha の 0 以下)は decimal になる。知らない書式も decimal。書式 `none` は何も出さない。
- `ol` の `li` の `value` 属性は `counter(list-item)` に効かない。`start` と `reversed` は効く。
- 引用符は深さ 0 が “ ”、それより深いと ‘ ’。`lang` が fr なら « »(どの深さも)、ja なら 「」『』、de なら „ “ ‚ ‘。`no-open-quote` は文字を出さずに深さだけ変える。
- `text-transform` は `StaticText` と、内容から作る名前に反映される。`aria-label`、`alt`、`placeholder`、リストマーカーには反映されない。テキスト入力の `value` はそのままで、子の `StaticText` だけが変換される。
- `capitalize` は語頭の文字だけを大文字にする。語は英数字とアポストロフィの連なりで、要素の境界をまたぐ(`<b>ac</b>ross` は `Ac` と `ross`)。`3rd` は変わらず、`x-ray` は `X-Ray`、`_under` は `_Under`。
- `white-space: pre-line` は改行をそのまま残し(`\n`)、改行の前後の空白と行頭・行末の空白を取り除く。

## 名前

- `aria-label` は連続する空白を 1 つにまとめるが、**前後の空白は取り除かない**。
- 中身から名前を作るとき(セルなど)、中にある `select` は `aria-label` ではなく**選ばれている選択肢の文字**で数える。
- 内容から作る名前も前後を取り除かない。ブロックの境界は空白 1 つになる。リストマーカーは含まれない。 flex / grid コンテナの子は、コンテナが `inline-flex` / `inline-grid` でもブロックとして扱われる(`<button style="display: inline-flex">いいね <span>12</span></button>` の名前は `いいね 12`、中の文字は `いいね` と `12`)。
- `label` から作る名前は、空白をまとめたうえで前後を取り除く。
- `label` はボタンにも効き、内容より優先される。
- `aria-labelledby` は `hidden` の要素も参照できる。参照先が 1 つも見つからなければ無視される。

## 値と状態

- `input type="date"` は `Date`、`time` は `InputTime`、`datetime-local` / `month` / `week` は `DateTime`。子は Chromium の中の部品で、英語(米国)の並び: `spinbutton "Month Month"`(名前とツールチップが同じ文字なので 2 回)、区切りの `StaticText`、最後に `button "Show date picker Show date picker"`。値が無い欄は `value=0` と `mm` / `dd` / `yyyy` / `--`。時刻は 12 時間制で、AM/PM の前は U+202F。`disabled` / `readonly` ではピッカーのボタンが無い。種類に合わない値は空として扱う。
- `type="file"` は `button`(名前は `Choose File` / `Choose Files`、値は `No file chosen`)。`type="color"` は `ColorWell` で、値は `#rrggbb`(色名も受け付け、色でなければ `#000000`)。`list` で `datalist` を指す入力欄は `combobox`。
- `type="range"` の値は範囲に収められ、最も近いステップに寄る。`type="number"` の数でない値は無い扱い。
- `required` が出るのはテキスト欄(`textbox` `searchbox` `spinbutton`)だけ。チェックボックス、`select`、日付には出ない。`readonly` も日付と時刻には出ない。
- `invalid` は、`aria-invalid` があればそれ(`false` 以外はすべて `invalid`)。無ければフォームの妥当性検証の結果だが、**空の必須テキスト欄は invalid にならない**(チェックボックス、ラジオボタン、`select`、日付は空で invalid)。`step` の不一致、`minlength` / `maxlength` も invalid にならない。`pattern` に合わない値は invalid(値が空のときと、`pattern` が正規表現として不正なときは invalid にならない)。`disabled` と `readonly` は検証されない。

- テキスト入力は、値があるときだけ値を `StaticText` の子として持つ。パスワードは文字数ぶんの `•`。
- `meter` や `progress` の値は 32 ビット浮動小数点を経由する(`0.6` は `0.6000000238418579`)。
- `aria-valuetext` があっても、スライダーの値は数値のまま。
- `aria-haspopup` と `aria-current` は、今のゴールデン形式には現れない(CDP 側のプロパティ名が違うため)。
- `contenteditable` が空、`true`、`plaintext-only` の要素(編集のホスト。大文字でも同じ。それ以外の値は無いのと同じ)は、ロールが何であっても、中身のテキストを値として持つ。そのかわり中身から名前を作らない(編集できる見出しやリンクやボタンは、`aria-label` などが無ければ名前が無い)。ロールが `textbox` なら `multiline` が付く(`aria-multiline="false"` のときだけ付かない。`searchbox` には付かない)。`aria-readonly` は無視される。編集のホストの中の要素(段落、リスト)は普通のロールのまま。
