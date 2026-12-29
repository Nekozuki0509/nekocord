//! コマンドやイベントの処理の中から、他のサービスとやり取りする。

use nekobus::{CallError, Event, Job, Participants, Rpc, Transaction, TxError};

use crate::{Bot, Cmd, Press};

impl Bot {
    fn bus(self) -> Result<nekobus::Ctx, CallError> {
        self.ctx().map_err(|e| CallError::Transport(e.to_string()))
    }
}

macro_rules! calls {
    ($($ty:ty: |$this:ident| $bot:expr;)+) => {$(
        impl $ty {
            /// 他のサービスに頼み、返事を待つ。
            pub async fn request<R: Rpc>(&self, req: &R) -> Result<R::Res, CallError> {
                let $this = self;
                $bot.bus()?.request(req).await
            }

            /// 複数の依頼を、全部反映されるか、全部取り消されるかのどちらかにする。`Err` を返すと取り消す。
            ///
            /// ぶつかると最初からやり直すので、中で返信などをしない。
            pub async fn transaction<T, E, Fut>(
                &self,
                services: impl Participants + Send,
                f: impl Fn(Transaction) -> Fut + Send + Sync,
            ) -> Result<T, E>
            where
                T: Send,
                E: TxError,
                Fut: Future<Output = Result<T, E>> + Send,
            {
                let $this = self;
                $bot.bus().map_err(anyhow::Error::from)?.transaction(services, f).await
            }

            /// 他のサービスにジョブを送る。相手が止まっていても、起動後に届く。
            pub async fn submit<J: Job>(&self, job: &J) -> Result<(), CallError> {
                let $this = self;
                $bot.bus()?.submit(job).await
            }

            /// 全サービスにイベントを出す。
            pub async fn publish<E: Event>(&self, event: &E) -> Result<(), CallError> {
                let $this = self;
                $bot.bus()?.publish(event).await
            }

            /// 警告やエラーではないことを、管理者に伝える。
            pub async fn notify(&self, text: impl Into<String>) -> Result<(), CallError> {
                let $this = self;
                $bot.bus()?.notify(text).await
            }
        }
    )+};
}
calls! {
    Bot: |bot| bot;
    Cmd: |cx| cx.bot;
    Press: |press| press.bot;
}
