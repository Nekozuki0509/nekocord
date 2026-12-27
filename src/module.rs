//! `service.add(BOT)`: 登録分を `Service` に載せ、届いた操作を振り分ける。

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use nekobus::{Ctx, Module, SERVICE_STARTED, Service, ServiceStarted};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Autocomplete, Bot, Cmd, HandlerError,
    command::CommandSpec,
    model::{Bind, Model},
    wire::{Deferred, InteractionCall},
};

/// ホストに伝える、このサービスの登録内容。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Registration {
    pub service: String,
    pub commands: Vec<CommandSpec>,
    pub durable: Vec<String>,
}

/// 待ち受けのために、登録がなくても受けるイベント
const ALWAYS: [&str; 2] = ["MESSAGE_CREATE", "MESSAGE_REACTION_ADD"];

impl Bot {
    fn registration(self, service: &str) -> Registration {
        let state = self.state();
        let commands: Vec<_> =
            state.commands.lock().unwrap().iter().map(|c| c.spec.clone()).collect();
        let durable: BTreeSet<_> = state
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.durable)
            .map(|e| e.kind.to_string())
            .collect();
        Registration { service: service.to_string(), commands, durable: durable.into_iter().collect() }
    }

    async fn register(self, ctx: Ctx) {
        let registration = self.registration(ctx.name());
        if registration.commands.is_empty() && registration.durable.is_empty() {
            return;
        }
        let result: Result<Result<(), String>, _> = ctx
            .call_timeout(&self.host_service(), &self.op("register"), &registration, Duration::from_secs(30))
            .await;
        match result {
            Ok(Ok(())) => {}
            Ok(Err(e)) => eprintln!("コマンドの登録に失敗: {e}"),
            // ホストが後から起動すれば、そのときに登録し直す
            Err(e) => eprintln!("ホストに登録できません: {e}"),
        }
    }

    async fn dispatch_event(self, kind: &'static str, durable: bool, json: String) -> anyhow::Result<()> {
        let state = self.state();
        if !durable {
            state.tap(kind, &json);
        }
        let regs: Vec<_> = state
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.kind == kind && e.durable == durable)
            .cloned()
            .collect();
        let json: Arc<str> = json.into();
        let runs = regs.into_iter().map(|reg| {
            let json = json.clone();
            async move {
                let guard = reg.guard.lock().unwrap().clone();
                // パニックしても他の処理は止めない
                let result = tokio::spawn((reg.run)(self, json, guard)).await;
                let error = match result {
                    Ok(Ok(())) => return true,
                    Ok(Err(error)) => error,
                    Err(e) => anyhow::anyhow!("panic: {e}"),
                };
                self.report(HandlerError { name: reg.name.to_string(), error, interaction: None }).await;
                false
            }
        });
        let ok = futures::future::join_all(runs).await.into_iter().all(|ok| ok);
        // 取りこぼせないイベントは、失敗したら届け直してもらう
        anyhow::ensure!(ok || !durable, "handler failed");
        Ok(())
    }

    async fn run_command(self, data: Value, deferred: Deferred) {
        let sub = data["data"]["options"][0].clone();
        let name = sub["name"].as_str().unwrap_or_default().to_string();
        let command = self
            .state()
            .commands
            .lock()
            .unwrap()
            .iter()
            .find(|c| c.spec.name == name)
            .cloned();
        let cx = Cmd::new(self, data, deferred);
        let Some(command) = command else {
            let _ = cx.reply_private("このコマンドは使えません").await;
            return;
        };
        if let Some(check) = &command.check
            && let Err(reason) = check(cx.clone())
        {
            let _ = cx.reply_private(reason).await;
            return;
        }
        let options = sub["options"].as_array().cloned().unwrap_or_default();
        let values = command
            .args
            .iter()
            .map(|(n, _)| options.iter().find(|o| o["name"] == n.as_str()).map(|o| o["value"].clone()))
            .collect();
        let result = tokio::spawn((command.run)(cx.clone(), values)).await;
        let error = match result {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e,
            Err(e) => anyhow::anyhow!("panic: {e}"),
        };
        self.report(HandlerError { name, error, interaction: Some(cx) }).await;
    }

    async fn complete(self, data: Value) -> anyhow::Result<Vec<(String, String)>> {
        let sub = data["data"]["options"][0].clone();
        let options = sub["options"].as_array().cloned().unwrap_or_default();
        let Some(focused) = options.iter().find(|o| o["focused"] == true).cloned() else {
            return Ok(Vec::new());
        };
        let complete = self
            .state()
            .commands
            .lock()
            .unwrap()
            .iter()
            .find(|c| sub["name"] == c.spec.name.as_str())
            .and_then(|c| c.args.iter().find(|(n, _)| focused["name"] == n.as_str()))
            .and_then(|(_, t)| t.autocomplete.clone());
        let Some(complete) = complete else { return Ok(Vec::new()) };

        let cx = Cmd::new(self, data.clone(), Deferred::None);
        let mut member = cx.member.clone();
        member.bind(Bind { bot: self, guild: cx.guild_id });
        let input = match &focused["value"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let choices = complete(Autocomplete {
            bot: self,
            user: cx.user.clone(),
            member,
            guild_id: cx.guild_id,
            channel_id: cx.channel_id,
            options,
            input,
        })
        .await?;
        Ok(choices.into_iter().map(|(n, v)| (n, v.to_string())).collect())
    }

    async fn interaction(self, call: InteractionCall) {
        let Ok(data) = serde_json::from_str::<Value>(&call.json) else { return };
        match data["type"].as_u64() {
            Some(2) => self.run_command(data, call.deferred).await,
            Some(3 | 5) => self.run_component(data, call.deferred).await,
            _ => {}
        }
    }
}

impl Module for Bot {
    fn install(self, service: &mut Service) {
        let state = self.state();
        let _ = state.ctx.set(service.ctx());

        service.handle(&self.op("interaction"), move |_, call: InteractionCall| async move {
            // 受け取ったことをすぐ返し、処理は裏で続ける
            tokio::spawn(self.interaction(call));
            Ok(())
        });
        service.handle(&self.op("autocomplete"), move |_, json: String| async move {
            self.complete(serde_json::from_str(&json)?).await
        });

        let mut topics: BTreeSet<(&'static str, bool)> =
            state.events.lock().unwrap().iter().map(|e| (e.kind, e.durable)).collect();
        topics.extend(ALWAYS.map(|k| (k, false)));
        for (kind, durable) in topics {
            let topic = self.op(&format!("ev.{kind}"));
            let run = move |_, json: String| self.dispatch_event(kind, durable, json);
            if durable {
                service.on_durable_event(&topic, run);
            } else {
                service.on_event(&topic, run);
            }
        }

        service.on_event(SERVICE_STARTED, move |ctx, started: ServiceStarted| async move {
            if started.service == self.host_service() && started.service != ctx.name() {
                self.register(ctx).await;
            }
            Ok(())
        });
        service.spawn(move |ctx| async move {
            self.register(ctx).await;
            Ok(())
        });
    }
}
