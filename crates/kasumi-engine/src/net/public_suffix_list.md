# public_suffix_list.deflate

`public_suffix_list.deflate` は [Public Suffix List](https://publicsuffix.org/)(Mozilla Foundation ほか)の規則を並べ替えて圧縮したもので、kasumi のバイナリに入る。もとのリストと同じく [Mozilla Public License 2.0](https://mozilla.org/MPL/2.0/) で提供される(kasumi のほかの部分は MIT)。

- もとのリスト: https://publicsuffix.org/list/public_suffix_list.dat
- この表を作り直す: `bun tools/psl-update.ts`(変換の内容はそのスクリプトのとおり。手で編集しない)
- どの版から作ったかは、展開した表の 1 行目にある
