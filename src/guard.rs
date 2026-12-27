//! コマンドやイベントを使える人・場所の制限。

use serde::{Deserialize, Serialize};

use crate::{ChannelId, RoleId, UserId};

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

macro_rules! guard_methods {
    ($($method:ident => $field:ident : $id:ty),+ $(,)?) => {
        impl Guard {
            $(pub fn $method<I: Into<$id>>(mut self, ids: impl IntoIterator<Item = I>) -> Self {
                self.$field.extend(ids.into_iter().map(Into::into));
                self
            })+
        }
    };
}
guard_methods!(
    include_users => users: UserId,
    include_roles => roles: RoleId,
    include_channels => channels: ChannelId,
    include_categories => categories: ChannelId,
    exclude_users => not_users: UserId,
    exclude_roles => not_roles: RoleId,
    exclude_channels => not_channels: ChannelId,
    exclude_categories => not_categories: ChannelId,
);

impl Guard {
    pub fn new() -> Self {
        Self::default()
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
        let who = (self.users.is_empty() && self.roles.is_empty())
            || user(&self.users)
            || role(&self.roles);
        let place = (self.channels.is_empty() && self.categories.is_empty())
            || channel(&self.channels)
            || category(&self.categories);
        !excluded && who && place
    }
}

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
}
