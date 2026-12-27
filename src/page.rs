//! 何回かに分けて取得する一覧。

use std::{collections::VecDeque, future::IntoFuture, marker::PhantomData};

use futures::{FutureExt, Stream, StreamExt, TryStreamExt, future::BoxFuture, stream::BoxStream};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{
    ApiError,
    model::{Bind, Model},
    req::Req,
    wire::Method,
};

/// `.await` で全部、`.stream()` で順に取得する。
#[must_use = ".await するまで実行されません"]
pub struct Paged<T> {
    bind: Bind,
    path: String,
    /// 1回の最大件数
    per_page: usize,
    limit: Option<usize>,
    cursor_key: &'static str,
    cursor: Option<u64>,
    /// 項目の中の ID の場所
    id_at: &'static str,
    _t: PhantomData<fn() -> T>,
}

impl<T: DeserializeOwned + Model + std::marker::Send + 'static> Paged<T> {
    pub(crate) fn new(
        bind: Bind,
        path: String,
        per_page: usize,
        cursor_key: &'static str,
        id_at: &'static str,
    ) -> Self {
        Self { bind, path, per_page, limit: None, cursor_key, cursor: None, id_at, _t: PhantomData }
    }

    /// 最大の件数。
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = Some(limit);
        self
    }

    /// この ID より前から取得する。
    pub fn before(mut self, id: impl Into<u64>) -> Self {
        self.cursor_key = "before";
        self.cursor = Some(id.into());
        self
    }

    /// この ID より後から取得する。
    pub fn after(mut self, id: impl Into<u64>) -> Self {
        self.cursor_key = "after";
        self.cursor = Some(id.into());
        self
    }

    async fn page(&mut self) -> Result<(Vec<T>, bool), ApiError> {
        let size = self.limit.map_or(self.per_page, |l| l.min(self.per_page));
        if size == 0 {
            return Ok((Vec::new(), false));
        }
        let mut req: Req<Vec<Value>> =
            Req::with(self.bind.bot, Method::Get, self.path.clone(), Box::new(crate::req::parse_json))
                .param("limit", size);
        if let Some(cursor) = self.cursor {
            req = req.param(self.cursor_key, cursor);
        }
        let raw = req.await?;
        let ids = raw.iter().filter_map(|v| v.pointer(self.id_at)?.as_str()?.parse::<u64>().ok());
        self.cursor = if self.cursor_key == "before" { ids.min() } else { ids.max() };
        let more = raw.len() == size && self.cursor.is_some();
        if let Some(limit) = &mut self.limit {
            *limit = limit.saturating_sub(raw.len());
        }
        let mut items = raw
            .into_iter()
            .map(serde_json::from_value)
            .collect::<Result<Vec<T>, _>>()
            .map_err(|e| ApiError::Transport(format!("応答を読めません: {e}")))?;
        items.bind(self.bind);
        Ok((items, more))
    }

    pub fn stream(self) -> impl Stream<Item = Result<T, ApiError>> + std::marker::Send + Unpin {
        let state = (self, VecDeque::new(), true);
        let stream: BoxStream<'static, _> =
            futures::stream::try_unfold(state, |(mut s, mut buf, mut more)| async move {
                loop {
                    if let Some(item) = buf.pop_front() {
                        return Ok(Some((item, (s, buf, more))));
                    }
                    if !more {
                        return Ok(None);
                    }
                    let (items, next) = s.page().await?;
                    buf.extend(items);
                    more = next;
                }
            })
            .boxed();
        stream
    }
}

impl<T: DeserializeOwned + Model + std::marker::Send + 'static> IntoFuture for Paged<T> {
    type Output = Result<Vec<T>, ApiError>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        self.stream().try_collect().boxed()
    }
}
