use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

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
        self.inner
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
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
        let value = self
            .inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()?;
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
        self.inner
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, value);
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
        let mut guard = self.inner.write().unwrap_or_else(PoisonError::into_inner);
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
