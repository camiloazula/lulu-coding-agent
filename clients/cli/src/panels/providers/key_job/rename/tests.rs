use agent::credentials::{CredentialError, MemoryStore};

use super::*;

/// A keyring whose `delete` blows up, after removing the entry or without.
struct BlowsUpOnDelete {
    inner: MemoryStore,
    removes_first: bool,
}

impl CredentialStore for BlowsUpOnDelete {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.inner.get(account)
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.inner.set(account, secret)
    }

    #[allow(
        clippy::panic,
        reason = "a backend that panics is what this store is for"
    )]
    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        if self.removes_first {
            self.inner.delete(account)?;
        }
        panic!("the backend blew up in delete");
    }

    fn is_available(&self) -> bool {
        true
    }
}

fn two_entries(removes_first: bool) -> (BlowsUpOnDelete, SecretString) {
    let key = SecretString::from("entry-bytes".to_string());
    let store = BlowsUpOnDelete {
        inner: MemoryStore::new(),
        removes_first,
    };
    store.inner.set("provider:old", &key).unwrap();
    store.inner.set("provider:new", &key).unwrap();
    (store, key)
}

/// A store that blows up in the middle of taking the old entry out is asked what
/// it holds, and the answer says it: the entry is gone (the rename is done), or
/// it is still there (the words say it could not be removed). The panic is not
/// the answer.
#[test]
fn a_store_that_blows_up_in_delete_is_asked_what_it_holds() {
    let (store, key) = two_entries(true);
    assert_eq!(
        drop_entry_guarded(&store, "provider:old", "provider:new", &key),
        Dropped::Done
    );
    let (store, key) = two_entries(false);
    assert_eq!(
        drop_entry_guarded(&store, "provider:old", "provider:new", &key),
        Dropped::NotDeleted
    );
}

/// A keyring that holds one entry for two spellings of a name (it folds case, as
/// the Windows Credential Manager does), whose `delete` removes the entry and
/// then blows up.
struct FoldingStore(MemoryStore);

impl CredentialStore for FoldingStore {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.0.get(&account.to_lowercase())
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        self.0.set(&account.to_lowercase(), secret)
    }

    #[allow(
        clippy::panic,
        reason = "a backend that panics is what this store is for"
    )]
    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.0.delete(&account.to_lowercase())?;
        panic!("the backend blew up in delete");
    }

    fn is_available(&self) -> bool {
        true
    }
}

/// A rename that only changed case has ONE entry, whatever it is called: after a
/// delete that blew up, the key is under it and the rename is done. Reading the
/// "old" name finds that very entry, which is no entry left behind.
#[test]
fn a_case_only_rename_on_a_folding_store_is_done_when_delete_blows_up() {
    let key = SecretString::from("entry-bytes".to_string());
    let store = FoldingStore(MemoryStore::new());
    store.set("provider:Groq", &key).unwrap();
    assert_eq!(
        drop_entry_guarded(&store, "provider:Groq", "provider:groq", &key),
        Dropped::Done
    );
    assert!(holds(&store, "provider:groq", &key), "the key is kept");
}
