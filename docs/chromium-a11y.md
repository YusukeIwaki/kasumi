# Chromium の a11y ツリーについて分かったこと

仕様(HTML-AAM, ARIA, AccName)からは読み取れず、ゴールデンや Chromium での実験から分かった規則。実装は `crates/kasumi-engine/src/a11y/`。新しく分かったことはここに足す。

## ノードが出るかどうか

- `p` は、**直下にインラインの内容が並んでいるブロック**のときだけ `paragraph` になる。空の `p`、ブロックの子を持つ `p`、`display: inline` の `p` は出ない(中身だけが出る)。`display: inline-block` の `p` は出る。`display: flex` の `p` は出ない。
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
- `br` は `LineBreak`、行ボックスは `InlineTextBox` になるが、どちらも正規化で落としている。

## ロール

- `header` / `footer` は、`article` `aside` `main` `nav` `section` の中では `sectionheader` / `sectionfooter`。外では `banner` / `contentinfo`。
- `th` は、`scope` があればそれに従う。無ければ、`thead` の中か、行のセルがすべて `th` なら `columnheader`、それ以外は `rowheader`。
- `caption` `thead` `tfoot` `th` などを持たない表は**レイアウト用の表**とみなされ、`LayoutTable` / `LayoutTableRow` / `LayoutTableCell` になる。`aria-label` を付けても変わらない。それらが無くても、セルの半数以上に枠線があるか、表と違う背景色が付いていればデータ用の表になる(セルが 1 つだけの表を除く)。
- `display: list-item` の要素は、タグに関係なく `listitem` になる。
- リストマーカーは、持ち主が `listitem` のときだけ `ListMarker`。`role` で別のロールになった `li` では、同じ文字列が `StaticText` として出る。
- `select` は `combobox` > `MenuListPopup` > `option`。`multiple` か `size` が 2 以上なら `listbox` > `option`。`optgroup` は `label` を名前にした `group` として `option` を包み、`select` の中の `hr` は `separator` になる。
- `details` は `group`、`summary` は `DisclosureTriangle`(開いていれば `expanded`)。`address` も `group`。
- `dl` / `dt` / `dd` は `DescriptionList` / `term` / `definition`。`figcaption` は `Figcaption`、`abbr` は `Abbr`、`legend` は `Legend`。
- `b` `i` `small` `span` `pre` は `generic`。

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
- 生成された文字も普通の文字と同じように空白がまとめられる(行頭の空白は消える)。`white-space: pre` でも、文字列の中の改行(`\a`)は空白として出る。
- `display: block` の疑似要素を持つ `p` は、ブロックの子を持つので `paragraph` にならない。
- 要素が `visibility: hidden` でも、疑似要素が `visible` なら文字は出る。
- `img` `input` `br` などの置換要素は疑似要素を持たない。
- `::marker` の `content` は `ListMarker` の名前になる。
- 内容から作る名前(ボタン、リンク、見出し、セル、`aria-labelledby` の参照先)には生成された文字が含まれる。
- `text-transform` は `StaticText` と、内容から作る名前に反映される。`aria-label`、`alt`、`placeholder`、リストマーカーには反映されない。テキスト入力の `value` はそのままで、子の `StaticText` だけが変換される。
- `capitalize` は語頭の文字だけを大文字にする。語は英数字とアポストロフィの連なりで、要素の境界をまたぐ(`<b>ac</b>ross` は `Ac` と `ross`)。`3rd` は変わらず、`x-ray` は `X-Ray`、`_under` は `_Under`。
- `white-space: pre-line` は改行をそのまま残し(`\n`)、改行の前後の空白と行頭・行末の空白を取り除く。

## 名前

- `aria-label` は連続する空白を 1 つにまとめるが、**前後の空白は取り除かない**。
- 中身から名前を作るとき(セルなど)、中にある `select` は `aria-label` ではなく**選ばれている選択肢の文字**で数える。
- 内容から作る名前も前後を取り除かない。ブロックの境界は空白 1 つになる。リストマーカーは含まれない。
- `label` から作る名前は、空白をまとめたうえで前後を取り除く。
- `label` はボタンにも効き、内容より優先される。
- `aria-labelledby` は `hidden` の要素も参照できる。参照先が 1 つも見つからなければ無視される。

## 値と状態

- テキスト入力は、値があるときだけ値を `StaticText` の子として持つ。パスワードは文字数ぶんの `•`。
- `meter` や `progress` の値は 32 ビット浮動小数点を経由する(`0.6` は `0.6000000238418579`)。
- `aria-valuetext` があっても、スライダーの値は数値のまま。
- `aria-haspopup` と `aria-current` は、今のゴールデン形式には現れない(CDP 側のプロパティ名が違うため)。
