//! 登録分を `Service` に載せ、届いた操作を振り分ける。

use std::{
    collections::BTreeSet,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use nekobus::{CallError, Ctx, SERVICE_STARTED, Service, ServiceStarted};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Autocomplete, Bot, Cmd, HandlerError,
    command::{CommandSpec, invoked},
    model::{Bind, Model},
    wire::{Deferred, InteractionCall},
};

/// ホストに伝える、このサービスの登録内容。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Registration {
    pub service: String,
    pub commands: Vec<CommandSpec>,
}

/// 待ち受けのために、登録がなくても受けるイベント
const ALWAYS: [&str; 2] = ["MESSAGE_CREATE", "MESSAGE_REACTION_ADD"];

impl Bot {
    fn registration(self, service: &str) -> Registration {
        let state = self.state();
        let commands: Vec<_> = state.commands.lock().unwrap().iter().map(|c| c.spec.clone()).collect();
        Registration { service: service.to_string(), commands }
    }

    async fn register(self, ctx: Ctx) {
        let registration = self.registration(ctx.name());
        if registration.commands.is_empty() {
            return;
        }
        let result: Result<Result<(), String>, _> = ctx
            .call_timeout(&self.host_service(), &self.op("register"), &registration, Duration::from_secs(30))
            .await;
        match result {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::error!("コマンドの登録に失敗: {e}"),
            // ホストが後から起動すれば、そのときに登録し直す
            Err(e @ CallError::Unreachable(_)) => tracing::info!("ホストの起動を待ちます: {e}"),
            Err(e) => tracing::warn!("ホストに登録できません: {e}"),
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
                self.report(HandlerError { bot: self, name: reg.name.to_string(), error, interaction: None }).await;
                false
            }
        });
        let ok = futures::future::join_all(runs).await.into_iter().all(|ok| ok);
        // 取りこぼせないイベントは、失敗したら届け直してもらう
        anyhow::ensure!(ok || !durable, "handler failed");
        Ok(())
    }

    async fn run_command(self, data: Value, deferred: Deferred) {
        let (name, sub) = invoked(&data);
        let options = sub["options"].as_array().cloned().unwrap_or_default();
        let command = self.state().commands.lock().unwrap().iter().find(|c| c.spec.path() == name).cloned();
        let cx = Cmd::new(self, data, deferred);
        let Some(command) = command else {
            let _ = cx.reply_private("このコマンドは使えません").await;
            return;
        };
        if let Some(reason) = command.checks.iter().find_map(|check| check(cx.clone()).err()) {
            let _ = cx.reply_private(reason).await;
            return;
        }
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
        self.report(HandlerError { bot: self, name, error, interaction: Some(cx) }).await;
    }

    async fn complete(self, data: Value) -> anyhow::Result<Vec<(String, Value)>> {
        let (name, sub) = invoked(&data);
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
            .find(|c| c.spec.path() == name)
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
        Ok(choices)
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

impl Bot {
    /// 届いた操作を受けるための登録。
    pub(crate) fn install(self, service: &mut Service) {
        service.handle(&self.op("interaction"), move |_, call: InteractionCall| async move {
            // 受け取ったことをすぐ返し、処理は裏で続ける
            tokio::spawn(self.interaction(call));
            Ok(())
        });
        service.handle(&self.op("autocomplete"), move |_, json: String| async move {
            self.complete(serde_json::from_str(&json)?).await
        });
        // ホストが登録内容を知らないとき(知らせを取りこぼしたなど)に聞かれる
        service.handle(&self.op("registration"), move |ctx, ()| async move { Ok(self.registration(ctx.name())) });
        service.on_event(SERVICE_STARTED, move |ctx, started: ServiceStarted| async move {
            if started.service == self.host_service() && started.service != ctx.name() {
                self.register(ctx).await;
            }
            Ok(())
        });

        // どのイベントを受けるかは、登録が出揃ってから決まる
        service.before_run(move |service| {
            let state = self.state();
            state.started.store(true, Ordering::Relaxed);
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
            service.spawn(move |ctx| async move {
                self.register(ctx).await;
                Ok(())
            });
        });
    }
}
