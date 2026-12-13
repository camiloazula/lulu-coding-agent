use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use config::Profile;

use crate::{profile_setting, RecoverPoisonedLock};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StateKey {
    owner: &'static str,
    name: &'static str,
    type_id: TypeId,
}

/// Session-scoped capability state.
///
/// This is deliberately a typed convenience store, not a security boundary:
/// absence must always mean "use defaults". Capabilities that need mutable
/// state should store their own synchronized type, e.g. `RwLock<HashSet<_>>`.
#[derive(Clone, Default)]
pub struct SessionState {
    inner: Arc<RwLock<HashMap<StateKey, Arc<dyn Any + Send + Sync>>>>,
}

impl SessionState {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        self.inner.write().recover_poisoned().clear();
    }

    pub fn get<T>(&self, owner: &'static str, name: &'static str) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        let key = StateKey {
            owner,
            name,
            type_id: TypeId::of::<T>(),
        };
        let value = self.inner.read().recover_poisoned().get(&key).cloned()?;
        Arc::downcast::<T>(value).ok()
    }

    pub fn set<T>(&self, owner: &'static str, name: &'static str, value: T) -> Arc<T>
    where
        T: Send + Sync + 'static,
    {
        let value = Arc::new(value);
        self.set_arc(owner, name, value.clone());
        value
    }

    pub fn set_arc<T>(&self, owner: &'static str, name: &'static str, value: Arc<T>)
    where
        T: Send + Sync + 'static,
    {
        let key = StateKey {
            owner,
            name,
            type_id: TypeId::of::<T>(),
        };
        self.inner.write().recover_poisoned().insert(key, value);
    }

    pub fn get_or_insert_with<T>(
        &self,
        owner: &'static str,
        name: &'static str,
        init: impl FnOnce() -> T,
    ) -> Arc<T>
    where
        T: Send + Sync + 'static,
    {
        if let Some(existing) = self.get(owner, name) {
            return existing;
        }
        let key = StateKey {
            owner,
            name,
            type_id: TypeId::of::<T>(),
        };
        let mut guard = self.inner.write().recover_poisoned();
        if let Some(existing) = guard.get(&key).cloned() {
            if let Ok(value) = Arc::downcast::<T>(existing) {
                return value;
            }
            let value = Arc::new(init());
            guard.insert(key, value.clone());
            return value;
        }
        let value = Arc::new(init());
        guard.insert(key, value.clone());
        value
    }
}

/// The values a session chose, by setting name.
#[derive(Default)]
struct LiveValues(RwLock<HashMap<String, String>>);

const OWNER: &str = "capabilities-core";
const KEY: &str = "live-settings";

impl SessionState {
    /// The value this session chose for the live setting `name`, or `None`
    /// when it kept the default. Cleared with the rest of the state at a
    /// session boundary.
    #[must_use]
    pub fn live_setting(&self, name: &str) -> Option<String> {
        self.get::<LiveValues>(OWNER, KEY)?
            .0
            .read()
            .recover_poisoned()
            .get(name)
            .cloned()
    }

    /// Record this session's value for the live setting `name`. The caller
    /// validates it against the declaration first.
    pub fn set_live_setting(&self, name: &str, value: &str) {
        self.get_or_insert_with(OWNER, KEY, LiveValues::default)
            .0
            .write()
            .recover_poisoned()
            .insert(name.to_string(), value.to_string());
    }

    /// Move this session's value of the live setting kept under `old` to
    /// `new`, replacing whatever `new` held; nothing happens when it chose
    /// none under `old`. For a setting kept per scope (the agent's effort, per
    /// provider) whose scope was renamed.
    pub fn move_live_setting(&self, old: &str, new: &str) {
        self.move_live_settings(&[(old.to_string(), new.to_string())]);
    }

    /// [`Self::move_live_setting`] for several `(old, new)` at once: every value
    /// leaves its old key before any is stored under a new one, so moves that
    /// chain or swap (`a` to `b` with `b` to `a`) lose nothing.
    pub fn move_live_settings(&self, moves: &[(String, String)]) {
        let Some(values) = self.get::<LiveValues>(OWNER, KEY) else {
            return;
        };
        let mut values = values.0.write().recover_poisoned();
        let taken: Vec<_> = moves
            .iter()
            .filter_map(|(old, new)| Some((new, values.remove(old)?)))
            .collect();
        for (new, value) in taken {
            values.insert(new.clone(), value);
        }
    }

    /// Forget this session's value of the live setting kept under `key`, so it
    /// runs at the declared default again; nothing happens when it chose none.
    /// For a setting kept per scope whose scope is gone.
    pub fn forget_live_setting(&self, key: &str) {
        let Some(values) = self.get::<LiveValues>(OWNER, KEY) else {
            return;
        };
        values.0.write().recover_poisoned().remove(key);
    }
}

impl SessionState {
    /// The profile this session uses: its own choice, else `default`, the
    /// configured one.
    #[must_use]
    pub fn profile(&self, default: Profile) -> Profile {
        Profile::parse(profile_setting(default).current(self)).unwrap_or(default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_is_typed_by_owner_name_and_type() {
        let state = SessionState::new();
        state.set("cap", "key", 7_u32);
        state.set("cap", "other", 9_u32);
        state.set("other", "key", "text".to_string());

        assert_eq!(*state.get::<u32>("cap", "key").unwrap(), 7);
        assert_eq!(*state.get::<u32>("cap", "other").unwrap(), 9);
        assert_eq!(
            state.get::<String>("other", "key").unwrap().as_str(),
            "text"
        );
        assert!(state.get::<String>("cap", "key").is_none());
    }

    #[test]
    fn clear_drops_session_values() {
        let state = SessionState::new();
        state.set("cap", "key", 7_u32);
        state.clear();
        assert!(state.get::<u32>("cap", "key").is_none());
    }
}
