# Changelog

Nothing has been released: no tags, no GitHub releases, no packages. LULU is
built from source (see the README). The first entry will be written with the
first release; `docs/backlog.md` keeps a draft.

## Unreleased

- **Breaking: the config file no longer stores provider keys.** A key lives
  in the OS keyring (macOS Keychain, Linux Secret Service, Windows Credential
  Manager); `config.yaml` records only `has_keyring_secret: true` for the
  provider. An `api_key:` an older file holds still loads and serves the
  session, and is not written back; moving it into the keyring is the next
  release step (the boot migration).
