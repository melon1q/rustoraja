use crate::{IrConfig, PlayerConfig};

/// 編集中の IR アカウント。最初の IR が Primary
pub struct IrAccounts {
    /// 利用できる IR の名前の順
    accounts: Vec<IrConfig>,
    primary: usize,
}

impl IrAccounts {
    /// `names`: 利用できる IR
    pub fn new(player: &PlayerConfig, names: &[String]) -> Self {
        let saved = &player.irconfig;
        let find = |name: &String| saved.iter().find(|ir| ir.irname == *name).cloned();
        let accounts = names.iter();
        let accounts = accounts.map(|name| find(name).unwrap_or_else(|| IrConfig::new(name)));
        let primary = saved.first().map(|ir| &ir.irname);
        let primary = names.iter().position(|name| Some(name) == primary);
        Self {
            accounts: accounts.collect(),
            primary: primary.unwrap_or(0),
        }
    }

    pub fn accounts(&self) -> &[IrConfig] {
        &self.accounts
    }

    pub fn account_mut(&mut self, index: usize) -> Option<&mut IrConfig> {
        self.accounts.get_mut(index)
    }

    pub fn primary(&self) -> usize {
        self.primary
    }

    pub fn set_primary(&mut self, index: usize) {
        self.primary = index;
    }

    /// ユーザー ID のある IR だけを、Primary を先頭にして保存する。利用できる IR がなければ何も変えない
    pub fn commit(&self, player: &mut PlayerConfig) {
        if self.accounts.is_empty() {
            return;
        }
        let order = std::iter::once(self.primary)
            .chain((0..self.accounts.len()).filter(|&index| index != self.primary));
        player.irconfig = order
            .filter_map(|index| self.accounts.get(index))
            .filter(|ir| !ir.userid().is_empty())
            .cloned()
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(name: &str, user: &str) -> IrConfig {
        let mut ir = IrConfig::new(name);
        ir.set_userid(user);
        ir
    }

    #[test]
    fn primary_account_is_saved_first() {
        let mut player = PlayerConfig::default();
        player.irconfig = vec![account("b", "user b"), account("gone", "x")];
        let names = ["a", "b", "c"].map(String::from);
        let mut accounts = IrAccounts::new(&player, &names);
        assert_eq!(accounts.primary(), 1);
        accounts.account_mut(2).unwrap().set_userid("user c");
        accounts.set_primary(2);
        accounts.commit(&mut player);
        let saved = player.irconfig.iter();
        let saved: Vec<_> = saved.map(|ir| (ir.irname.as_str(), ir.userid())).collect();
        assert_eq!(saved, [("c", "user c".into()), ("b", "user b".into())]);

        let before = player.irconfig.clone();
        IrAccounts::new(&player, &[]).commit(&mut player);
        assert_eq!(player.irconfig, before, "accounts survive without any IR");
    }
}
