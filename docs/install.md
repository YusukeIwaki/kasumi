# インストール

kasumi は `kasumi` というバイナリ 1 つ。起動すると WebDriver BiDi を WebSocket で待ち受ける。

```sh
kasumi --port 9222   # BiDi listening on ws://127.0.0.1:9222/session
```

- `--host <address>`: 待ち受けるアドレス(既定は `127.0.0.1`)
- `--port <port>`: 待ち受けるポート(既定は空いているポート。起動時の 1 行目に出る)
- `--version`: バージョンと、どのコミットのビルドか

JavaScriptCore と TLS は OS のものを使うので、Linux ではパッケージが要る。

## nightly ビルド

1 日 1 回(日本時間の早朝)、main が変わっていれば release ビルドを作り、[`nightly` プレリリース](https://github.com/YusukeIwaki/kasumi/releases/tag/nightly)を置き換えている(`.github/workflows/nightly.yml`)。その環境で全テストを通したものだけを置く。例外は `kasumi-macos-arm64` で、Intel のランナーでクロスコンパイルしており、実行しての確認はしていない(同じソースの `amd64` 版でテストしている。署名は両方にして、`arm64` 版は署名と entitlement があることだけを確かめる)。macOS でテストが落ちた日は、Linux のものだけになる。すぐに欲しいときは、ワークフローを手で実行する。

| ファイル | 動く環境 | 実行時に必要なパッケージ |
| --- | --- | --- |
| `kasumi-linux-{amd64,arm64}-gnu.tar.gz` | Debian 12 以降、Ubuntu 24.04 以降 | `libjavascriptcoregtk-4.1-0`、`ca-certificates` |
| `kasumi-linux-{amd64,arm64}-musl.tar.gz` | Alpine 3.22 以降 | `webkit2gtk-4.1` |
| `kasumi-macos-{arm64,amd64}.tar.gz` | macOS(Apple シリコン、Intel) | なし |

`arm64` は、Apple シリコンの Mac の Docker で Rosetta を使わずに動く。

## macOS

```sh
curl -fsSL https://github.com/YusukeIwaki/kasumi/releases/download/nightly/kasumi-macos-arm64.tar.gz | tar -xz
./kasumi --port 9222
```

バイナリは、JavaScriptCore の JIT に要る entitlement(`com.apple.security.cs.allow-jit`)を付けてアドホック署名してある。署名はファイルの中にあるので、tar で展開しても、コピーしても保たれる。`codesign -s - -f kasumi` のように entitlement なしで署名し直すと JIT が切れ、スクリプトが数十倍遅くなる(エラーにはならない)。付け直すには、リポジトリの `crates/kasumi/macos.entitlements` を `--entitlements` に渡す。

JIT はメモリを使う(300 BrowsingContext で約 25% 増。[計測](profiling_notes.md#jit))。メモリを優先するなら `JSC_useJIT=false ./kasumi` で切れる。

## Linux

```sh
sudo apt-get install -y libjavascriptcoregtk-4.1-0 ca-certificates
curl -fsSL https://github.com/YusukeIwaki/kasumi/releases/download/nightly/kasumi-linux-amd64-gnu.tar.gz | tar -xz
./kasumi --port 9222
```

## Docker

```dockerfile
FROM debian:bookworm-slim
ARG TARGETARCH
RUN apt-get update \
 && apt-get install -y --no-install-recommends libjavascriptcoregtk-4.1-0 ca-certificates \
 && rm -rf /var/lib/apt/lists/*
ADD https://github.com/YusukeIwaki/kasumi/releases/download/nightly/kasumi-linux-${TARGETARCH}-gnu.tar.gz /tmp/kasumi.tar.gz
RUN tar -xzf /tmp/kasumi.tar.gz -C /usr/local/bin && rm /tmp/kasumi.tar.gz
EXPOSE 9222
CMD ["kasumi", "--host", "0.0.0.0", "--port", "9222"]
```

Alpine なら、`FROM alpine:3.22`、`RUN apk add --no-cache webkit2gtk-4.1`、ファイル名の `gnu` を `musl` に替える。

## ソースからビルドする

[development.md](development.md)。macOS では、ビルドのあとに `sh tools/sign-macos.sh target/release/kasumi` で署名する(しないと JIT が効かない)。

## 環境変数

| 変数 | 意味 |
| --- | --- |
| `SSL_CERT_FILE` / `SSL_CERT_DIR` | Linux で、信頼する証明書の場所を変える(OpenSSL の既定に従う) |
| `KASUMI_ATTENTION_MS` | 文書を「注目中」として扱う時間(既定 10 秒)。過ぎるとタイマーを間引く |
| `KASUMI_IDLE_CONNECTION_MS` | 使い終わった接続を閉じるまでの時間(既定 5 分) |
| `KASUMI_RESOLVE` | テスト用。名前を別の名前やアドレスに接続させる |

意味と経緯は [engine.md](engine.md)。
