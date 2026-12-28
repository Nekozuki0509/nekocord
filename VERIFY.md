# 実機確認の手順

テストは偽の Discord で行っているので、本物の Discord と音声サーバーではまだ確認していない。

## 準備

1. 確認用のサーバーと bot を用意する(本番用でないもの)
2. Developer Portal の Bot で **Message Content Intent** を有効にする
3. OAuth2 の URL で招待する。scope は `bot` と `applications.commands`。権限は確認用サーバーなら Administrator が簡単
4. 起動する

```sh
DISCORD_TOKEN=... GUILD_ID=サーバーのID cargo run --example check
```

## 確認

| 操作 | 期待する結果 |
|---|---|
| チャンネルに `ping` | `pong` が返る |
| `/check buttons` | 確認 → 左右のボタン。押すと文面が変わる。30秒放置で時間切れ |
| `/check join` | 別の人が参加を押すと人数が増える。締め切れるのは実行した人だけ |
| `/check select` | 30件がページに分かれ、選ぶと文面が変わる |
| `/check modal` | 入力欄が開き、送信すると名前を返す |
| `/check echo` | 言葉の候補が出る。回数の分だけ繰り返す |
| `/check admin` | チャンネルができて3秒後に消える。監査ログに理由が残る |
| `/check persist` | メニューとボタンが出る。bot を再起動した後も、選択とボタンが動く |
| `/check play` | 参加して2秒の音が鳴り、退出する。「動作確認 をプレイ中」になる |

## 失敗したとき

端末の出力と、押した操作を控えておく。
起動直後に終了する場合は、トークンか Message Content Intent の設定を確認する。

## NATS で分けて動かす場合

`nats-server -js` を起動し、ホスト側と処理側を `Service::nats` にして、別々のプロセスで動かす。
