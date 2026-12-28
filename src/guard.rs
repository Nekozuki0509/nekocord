//! コマンドやイベントを使える人・場所の制限。

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{Channel, ChannelId, Member, Message, Press, RoleId, User, UserId, VoiceState};

/// 「誰が(ユーザーかロール)」かつ「どこで(チャンネルかカテゴリ)」。
/// それぞれの中はどれか1つでよく、指定がなければ全員・全部。除外が優先。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Guard {
    pub(crate) users: Vec<UserId>,
    pub(crate) roles: Vec<RoleId>,
    pub(crate) channels: Vec<ChannelId>,
    pub(crate) categories: Vec<ChannelId>,
    pub(crate) not_users: Vec<UserId>,
    pub(crate) not_roles: Vec<RoleId>,
    pub(crate) not_channels: Vec<ChannelId>,
    pub(crate) not_categories: Vec<ChannelId>,
    pub(crate) not_bots: bool,
}

/// 判定に使う、実際の実行者と場所。
#[derive(Clone, Debug, Default)]
pub struct Scope {
    pub user: Option<UserId>,
    pub roles: Vec<RoleId>,
    pub channel: Option<ChannelId>,
    pub category: Option<ChannelId>,
    pub is_bot: bool,
}

macro_rules! setter {
    ($($method:ident => $field:ident : $id:ty),+ $(,)?) => {$(
        pub fn $method<X: Into<$id>>(mut self, ids: impl IntoIterator<Item = X>) -> Self {
            self.guard_mut().$field.extend(ids.into_iter().map(Into::into));
            self
        }
    )+};
}
pub(crate) use setter;

/// 「誰が」の制限。使う型は `guard_mut` を持つ。
macro_rules! who_setters {
    () => {
        $crate::guard::setter!(
            include_users => users: $crate::UserId,
            include_roles => roles: $crate::RoleId,
            exclude_users => not_users: $crate::UserId,
            exclude_roles => not_roles: $crate::RoleId,
        );
    };
}
pub(crate) use who_setters;

/// 「誰が」と「どこで」の制限。
macro_rules! guard_setters {
    () => {
        $crate::guard::who_setters!();
        $crate::guard::setter!(
            include_channels => channels: $crate::ChannelId,
            include_categories => categories: $crate::ChannelId,
            exclude_channels => not_channels: $crate::ChannelId,
            exclude_categories => not_categories: $crate::ChannelId,
        );
    };
}
pub(crate) use guard_setters;

/// ボタンなどを操作できる人の制限。使う型は `allow_mut` を持つ。
macro_rules! allow_setters {
    () => {
        fn guard_mut(&mut self) -> &mut $crate::Guard {
            &mut self.allow_mut().guard
        }
        $crate::guard::who_setters!();

        /// 操作できる条件。`include_*` などと両方を満たす必要がある。
        pub fn filter(
            mut self,
            f: impl Fn(&$crate::Press) -> bool + std::marker::Send + Sync + 'static,
        ) -> Self {
            self.allow_mut().filters.push(std::sync::Arc::new(f));
            self
        }
    };
}
pub(crate) use allow_setters;

type PressFilter = Arc<dyn Fn(&Press) -> bool + Send + Sync>;

/// ボタンなどを操作できる人。
#[derive(Clone, Default)]
pub(crate) struct Allow {
    pub guard: Guard,
    pub filters: Vec<PressFilter>,
}

impl Allow {
    pub fn allows(&self, press: &Press) -> bool {
        self.guard.allows(&press.scope()) && self.filters.iter().all(|f| f(press))
    }
}

impl Guard {
    pub fn new() -> Self {
        Self::default()
    }

    fn guard_mut(&mut self) -> &mut Guard {
        self
    }
    guard_setters!();

    pub fn exclude_bots(mut self) -> Self {
        self.not_bots = true;
        self
    }

    pub(crate) fn merge(&mut self, other: &Guard) {
        self.users.extend(&other.users);
        self.roles.extend(&other.roles);
        self.channels.extend(&other.channels);
        self.categories.extend(&other.categories);
        self.not_users.extend(&other.not_users);
        self.not_roles.extend(&other.not_roles);
        self.not_channels.extend(&other.not_channels);
        self.not_categories.extend(&other.not_categories);
        self.not_bots |= other.not_bots;
    }

    pub(crate) fn needs_category(&self) -> bool {
        !self.categories.is_empty() || !self.not_categories.is_empty()
    }

    pub fn allows(&self, s: &Scope) -> bool {
        let user = |list: &[UserId]| s.user.is_some_and(|u| list.contains(&u));
        let role = |list: &[RoleId]| s.roles.iter().any(|r| list.contains(r));
        let channel = |list: &[ChannelId]| s.channel.is_some_and(|c| list.contains(&c));
        let category = |list: &[ChannelId]| s.category.is_some_and(|c| list.contains(&c));

        let excluded = (self.not_bots && s.is_bot)
            || user(&self.not_users)
            || role(&self.not_roles)
            || channel(&self.not_channels)
            || category(&self.not_categories);
        let who = (self.users.is_empty() && self.roles.is_empty()) || user(&self.users) || role(&self.roles);
        let place = (self.channels.is_empty() && self.categories.is_empty())
            || channel(&self.channels)
            || category(&self.categories);
        !excluded && who && place
    }
}

// ───────────── 一覧の絞り込み ─────────────

/// 実行者や場所が分かるデータ。
pub trait Scoped {
    fn scope(&self) -> Scope;
}
impl Scoped for VoiceState {
    fn scope(&self) -> Scope {
        let who = match &self.member {
            Some(m) => m.scope(),
            None => Scope { user: Some(self.user_id), ..Scope::default() },
        };
        Scope { channel: self.channel_id, ..who }
    }
}
impl Scoped for User {
    fn scope(&self) -> Scope {
        Scope { user: Some(self.id), is_bot: self.bot, ..Scope::default() }
    }
}
impl Scoped for Member {
    fn scope(&self) -> Scope {
        Scope { roles: self.roles.clone(), ..self.user.scope() }
    }
}
impl Scoped for Message {
    fn scope(&self) -> Scope {
        Scope {
            roles: self.member.as_ref().map(|m| m.roles.clone()).unwrap_or_default(),
            channel: Some(self.channel_id),
            ..self.author.scope()
        }
    }
}
impl Scoped for Channel {
    fn scope(&self) -> Scope {
        Scope { channel: Some(self.id), category: self.parent_id, ..Scope::default() }
    }
}
impl<T: Scoped + ?Sized> Scoped for &T {
    fn scope(&self) -> Scope {
        (**self).scope()
    }
}

/// [`Narrow`] で絞り込んだ iterator。続けて付けた条件は [`Guard`] と同じ規則でまとめる。
#[derive(Clone)]
#[must_use = "iterator は使うまで何もしません"]
pub struct Narrowed<I> {
    iter: I,
    guard: Guard,
}

impl<I: Iterator<Item: Scoped>> Iterator for Narrowed<I> {
    type Item = I::Item;
    fn next(&mut self) -> Option<I::Item> {
        let Self { iter, guard } = self;
        iter.find(|item| guard.allows(&item.scope()))
    }
}

impl<I> Narrowed<I> {
    fn guard_mut(&mut self) -> &mut Guard {
        &mut self.guard
    }
    guard_setters!();

    pub fn exclude_bots(mut self) -> Self {
        self.guard.not_bots = true;
        self
    }
}

macro_rules! narrow {
    ($($method:ident: $id:ty),+ $(,)?) => {
        /// メンバー、メッセージ、チャンネルなどの iterator を `filter` の代わりに絞る。
        ///
        /// ```ignore
        /// let staff = guild.members().await?.into_iter().include_roles([STAFF]).exclude_bots();
        /// ```
        pub trait Narrow: Iterator<Item: Scoped> + Sized {
            /// まとめて用意した条件で絞る。
            fn guard(self, guard: &Guard) -> Narrowed<Self> {
                Narrowed { iter: self, guard: guard.clone() }
            }
            fn exclude_bots(self) -> Narrowed<Self> {
                self.guard(&Guard::new().exclude_bots())
            }
            $(fn $method<T: Into<$id>>(self, ids: impl IntoIterator<Item = T>) -> Narrowed<Self> {
                self.guard(&Guard::new().$method(ids))
            })+
        }
    };
}
narrow!(
    include_users: UserId,
    include_roles: RoleId,
    include_channels: ChannelId,
    include_categories: ChannelId,
    exclude_users: UserId,
    exclude_roles: RoleId,
    exclude_channels: ChannelId,
    exclude_categories: ChannelId,
);
impl<I: Iterator<Item: Scoped>> Narrow for I {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_and_where() {
        let g = Guard::new()
            .include_users([UserId(1)])
            .include_roles([RoleId(10)])
            .include_channels([ChannelId(5)])
            .exclude_users([UserId(2)]);
        let scope = |user, roles: &[u64], channel| Scope {
            user: Some(UserId(user)),
            roles: roles.iter().map(|r| RoleId(*r)).collect(),
            channel: Some(ChannelId(channel)),
            ..Scope::default()
        };
        assert!(g.allows(&scope(1, &[], 5)));
        assert!(g.allows(&scope(3, &[10], 5)));
        assert!(!g.allows(&scope(3, &[], 5)));
        assert!(!g.allows(&scope(1, &[], 6)));
        assert!(!g.allows(&scope(2, &[10], 5)));
        assert!(Guard::new().allows(&Scope::default()));
    }

    #[test]
    fn iterators() {
        let member = |id, roles: &[u64], bot| Member {
            user: User { id: UserId(id), bot, ..User::default() },
            roles: roles.iter().map(|r| RoleId(*r)).collect(),
            ..Member::default()
        };
        let all = [member(1, &[], false), member(2, &[10], false), member(3, &[10], true)];
        let ids = |it: &mut dyn Iterator<Item = &Member>| it.map(|m| m.user.id.0).collect::<Vec<_>>();
        assert_eq!(ids(&mut all.iter().include_roles([RoleId(10)])), [2, 3]);
        assert_eq!(ids(&mut all.iter().include_roles([RoleId(10)]).exclude_bots()), [2]);
        // Guard と同じく、ユーザーとロールはどちらかに当てはまればよい
        assert_eq!(ids(&mut all.iter().include_users([UserId(1)]).include_roles([RoleId(10)])), [1, 2, 3]);
        assert_eq!(ids(&mut all.iter().filter(|m| !m.user.bot).exclude_users([UserId(1)])), [2]);
    }
}
