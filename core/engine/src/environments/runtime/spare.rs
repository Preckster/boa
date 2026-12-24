use thin_vec::ThinVec;

use super::DeclarativeEnvironment;
use crate::JsValue;

/// Memory of environments that ended, for the next ones.
///
/// Nearly every call that has an environment needs two lists: one for its environments and one for the
/// variables. When it returns and nothing kept the environment, both come here and the next call takes them.
/// All lists in here are empty, so there is nothing that the collector would have to see.
#[derive(Debug, Default)]
pub(crate) struct SpareEnvironments {
    environments: Vec<ThinVec<DeclarativeEnvironment>>,
    bindings: Vec<Vec<Option<JsValue>>>,
}

impl SpareEnvironments {
    /// How many lists of each kind are kept.
    const COUNT: usize = 32;
    /// The most environments for which a list that is kept has room.
    const ENVIRONMENTS: usize = 8;
    /// The most variables for which a list that is kept has room.
    const BINDINGS: usize = 32;

    /// An empty list for environments, with room for one at least.
    #[inline]
    pub(super) fn take_environments(&mut self) -> ThinVec<DeclarativeEnvironment> {
        self.environments.pop().unwrap_or_else(|| {
            let mut list = ThinVec::new();
            // Nearly every call has one or two, and `ThinVec` begins with four.
            list.reserve_exact(1);
            list
        })
    }

    /// An empty list for variables.
    #[inline]
    pub(super) fn take_bindings(&mut self) -> Vec<Option<JsValue>> {
        self.bindings.pop().unwrap_or_default()
    }

    /// Drops the environments and keeps the memory.
    #[inline]
    pub(super) fn keep_environments(&mut self, mut list: ThinVec<DeclarativeEnvironment>) {
        while !list.is_empty() {
            self.drop_last(&mut list);
        }
        if list.capacity() <= Self::ENVIRONMENTS && self.environments.len() < Self::COUNT {
            self.environments.push(list);
        }
    }

    /// Drops the last environment of a list and keeps the memory of its variables.
    #[inline]
    pub(super) fn drop_last(&mut self, list: &mut ThinVec<DeclarativeEnvironment>) {
        let Some(environment) = list.last_mut() else {
            return;
        };
        let bindings = environment.take_memory();
        if (1..=Self::BINDINGS).contains(&bindings.capacity()) && self.bindings.len() < Self::COUNT
        {
            self.bindings.push(bindings);
        }
        // Not `pop`, which would copy the environment out.
        list.truncate(list.len() - 1);
    }

    /// How many lists of each kind there are.
    #[cfg(test)]
    pub(crate) fn len(&self) -> (usize, usize) {
        (self.environments.len(), self.bindings.len())
    }
}
