# layout-flex-nested

`site/` は生成物。中身を変えるときは `generate.ts` を直して作り直し、ゴールデンを採取し直す。

```sh
bun fixtures/layout-flex-nested/generate.ts
bun run golden layout-flex-nested
```

1 回のレイアウトで配置した箱の数は `tests/bidi/flex_layout.test.ts` が確かめる。時間は `bun tools/layout-time.ts` で測る。
