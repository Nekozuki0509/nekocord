# nekocord

Discord bot 用の Rust ライブラリ。Discord に接続する部分(ホスト)と bot の処理を、同じプロセスにも別プロセスにも置ける。
土台は twilight 0.17 と songbird 0.6、サービス間の通信は [nekobus](https://github.com/Nekozuki0509/nekobus)。

crates.io には公開しない。

## 使い方

```toml
[dependencies]
nekocord = { git = "https://github.com/Nekozuki0509/nekocord" }
anyhow = "1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust
use nekocord::{nekobus::Service, *};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut service = Service::local("main");            // NATS なし
    // let mut service = Service::nats("myproj", "main", url).await?;
    let bot = Bot::new(&mut service);
    service.add(Discord::host(std::env::var("DISCORD_TOKEN")?).intents(Intents::MESSAGE_CONTENT));

    bot.on(|m: MessageCreate| async move {
        if m.content == "ping" {
            m.reply("pong").await?;
        }
        anyhow::Ok(())
    })
    .exclude_bots();
    bot.command("hello", "あいさつ").handle(hello);      // /main hello

    service.run().await
}

async fn hello(cx: Cmd) -> anyhow::Result<()> {
    cx.reply("こんにちは").await?;
    Ok(())
}
```

`Bot` はコピーできるので、定期処理などには引数で渡す。処理の中では `cx.bot`、`press.bot`、`m.bot`(イベント)から取り出せる。
コマンドとイベントは `service.run` より前に登録する(後だとパニックする)。

書き方の全体は [examples/tour.rs](examples/tour.rs) にまとめてある。

## 再起動後も動くボタンと選択メニュー

処理は起動時に名前で登録し、部品は実行時に組み立てる。`custom_id` に名前とキーが入るので、bot 側は何も覚えない。

```rust,ignore
bot.component("wolf.kick").handle(|press: Press, game_id: String| async move {
    // 選ばれた値は press.values。状態は game_id で DB から読む
    anyhow::Ok(())
});

let menu = cx.bot.select("wolf.kick", &game_id).options(&alive, |p| (p.name.clone(), p.id.to_string()))?;
let skip = cx.bot.button("wolf.skip", &game_id, Button::secondary("飛ばす"))?;
ch.send("追放する人を選んでください").components([menu, row([skip])]).await?;
```

- 押した人に権利があるか、今その操作をしてよいかは、処理の中で確かめる
- 名前を変えると、送信済みの部品は動かなくなる
- 名前に `:` は使えない。`custom_id` 全体で 100 文字まで。選択肢は 25 件まで

## 分けて動かす

| プロセス | Service | 載せるもの |
|---|---|---|
| Discord に接続する(1つだけ) | `Service::nats("myproj", "discord", url)` | `Discord::host(token)` |
| bot の処理(いくつでも) | `Service::nats("myproj", "minecraft", url)` | `Bot::new(&mut service)` |

1つ目の引数はプロジェクト名で、全プロセスで同じ値にする。コマンドは `/サービス名 コマンド名` になる。2つ目の bot は `Bot::named(&mut service, "sub")` と `Discord::host(t).named("sub")`(サービス名は `discord-sub`)。
接続役のサービス名を変えるなら、処理側で `Bot::new(&mut service).hosted_by("名前")` とし、接続役では `service.ordered_jobs()` も呼ぶ(`.queued()` の順番を保つため)。

## 他のサービスを呼ぶ

処理の中から、そのまま呼べる(型の作り方は nekobus の README)。

```rust,ignore
async fn call(cx: Cmd) -> anyhow::Result<()> {
    let text = cx.request(&Greet { name: "ねこ".into() }).await?; // 返事を待つ
    cx.reply(text).await?;
    Ok(())
}
```

`transaction`(まとめて頼む)、`submit`(ジョブ)、`publish`(イベント)、`notify`(管理者への知らせ)も同じ。`Cmd` と `Press` のほか、イベントの処理では `m.bot.request(..)` のように使う。

## 管理者への知らせ

```rust,ignore
service.add(Discord::host(token).report_to(ReportTo::channel(CHANNEL).user(ADMIN).role(STAFF)));
```

全サービスの警告、エラー、パニック、終了した理由を、このチャンネルにメンション付きで投稿する。各サービスでの設定は要らない(出し方は nekobus の README)。

- ハンドラの失敗も含む。`bot.on_error` を設定した場合は、その中で `tracing::error!` を呼んだものだけ
- `discord` が止まっている間の分は、起動後に届く(一度起動した後から)。NATS が止まっている間の分は届かない
- bot には、そのチャンネルを見る権限と、メッセージを送る権限が要る

## コマンドの定義

入れ子が、そのままコマンドの階層になる。

```rust,ignore
bot.commands([
    command("join", "ボイスチャンネルに参加").handle(join), // /svc join
    group("dic", "辞書関係").commands([
        command("show", "登録されている単語").handle(dic_show), // /svc dic show
        command("add", "単語を登録") // /svc dic add
            .arg("word", Type::STRING, "単語")
            .arg("read", Type::STRING, "読み方")
            .handle(dic_add),
    ]),
    // グループに付けた制限は、中のコマンドすべてに効く
    group("admin", "管理").permission(Permissions::ADMINISTRATOR).commands([
        command("reset", "全部消す").handle(reset),
    ]),
]);
```

1つだけなら `bot.command("ping", "応答を確かめる").handle(ping);` でもよい。

## `/help`

`Discord::host` が自動で作る。書くことは何もなく、どのサービスのコマンドも載る。`help` という名前のサービスは作れない。

- `/help` その人が使えるコマンドを、本人にだけ見せる
- `/help command: bank admin` その下のコマンドだけ。1つに絞ると引数も出る(入力中に候補が出る)
- `/help public: True` 全部のコマンドを、必要な権限や制限と一緒に、全員に見える形で出す(管理者だけ)。自分の分を見るボタンが付く

載るのは、ホストが起動してから一度でも動いたサービスのもの。`.check(..)` と `.filter(..)` の条件は処理側にしかないので、表示に反映されない。
サービス名の直下はコマンドとグループを合わせて25個、1グループのコマンドも25個まで。グループの中にグループは置けない(Discord の制限)。

## 使える人や場所を絞る

コマンド、イベント、ボタン、`confirm`、選択メニュー、待ち受けで、同じ書き方が使える。

```rust,ignore
bot.on(on_message).filter(|m| m.content.starts_with('!')).exclude_bots();
bot.component("add").include_roles([STAFF]).handle(add);
cx.confirm("実行しますか？").filter(|press| press.user.id == owner).await?;

// 取得した一覧の iterator にも使える
for m in guild.members().await?.into_iter().include_roles([STAFF]).exclude_bots() { /* .. */ }
```

`filter` と `include_*` / `exclude_*` は、すべて満たす必要がある。`include_users` と `include_roles` はどちらかでよい。

## データをサービス間で渡す

`Member`、`Message`、`Role`、`MemberRef`、イベントなどは、そのまま `call` や `send` で渡せて、受け取った側でもメソッドで操作できる。

```rust,ignore
service.handle("kick", |_, member: Member| async move {
    member.kick().await?;
    Ok(())
});
```

受け取る側も `Bot::new` で bot を作っておく(2つ目の bot なら同じ名前の `Bot::named(..)`)。`Cmd` と `Press` は渡せない。
`Webhook` はトークンも一緒に渡る。

## ビルドと実行に必要なもの

- 音声(`voice` フィーチャー、既定で有効)は、ビルドに libopus か cmake が必要
- YouTube などの再生は、ホストのマシンに `yt-dlp` が必要
- 音声が不要なら `default-features = false`(`Discord::host` を使わないプロセスはこれでよい)

## 注意

- NATS 経由の1回の送信は標準で 1MB まで(添付ファイルや `play_bytes` を含む)
- NATS に接続できれば bot を操作できるので、localhost に限るか認証を設定する
- `choose!` などの待ち受けはメモリ上にあるので、再起動すると失われる。再起動後も動かすものは `bot.component` を使う。同じサービスは1つだけ動かす
- 特権 Intent は `.intents(Intents::MESSAGE_CONTENT | Intents::GUILD_MEMBERS)` のように足す。それ以外は最初から受け取る
- 取りこぼせないイベント(`bot.on_durable`)は NATS が保存する。受けるサービスを一度も起動していないと残らない

設計から決めた細部は [DECISIONS.md](DECISIONS.md)、実機での確認は [VERIFY.md](VERIFY.md)。
