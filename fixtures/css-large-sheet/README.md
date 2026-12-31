# css-large-sheet

`site/` は生成物。中身を変えるときは `generate.ts` を直して作り直し、ゴールデンを採取し直す。

```sh
bun fixtures/css-large-sheet/generate.ts
bun run golden css-large-sheet
```

スタイル計算の時間は `bun tools/style-time.ts` で測る。
