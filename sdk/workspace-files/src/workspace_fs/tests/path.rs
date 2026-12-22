//! Where a path lands: the workspace root it is under, its spelling, and the resolvers.

use super::*;

#[test]
fn resolve_existing_selects_the_containing_workspace_root() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    std::fs::write(second.path().join("file.rs"), "fn main() {}\n").unwrap();

    let resolved = resolve_existing(
        &[first.path().to_path_buf(), second.path().to_path_buf()],
        Some(&second.path().join("file.rs")),
    )
    .unwrap();

    assert_eq!(resolved.root, second.path());
    assert_eq!(resolved.path, second.path().join("file.rs"));
}

/// The disk's name of a place is spelled as a child process and a reader take
/// it: on Windows, without `\\?\`.
#[test]
fn the_disks_name_of_a_folder_has_no_verbatim_prefix() {
    let (workspace, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(outside.path().join("notes.txt"), "beside").unwrap();

    let found = resolve_existing_anywhere(
        &[workspace.path().to_path_buf()],
        Some(&outside.path().join("notes.txt")),
    )
    .unwrap();

    for place in [found.root, found.path] {
        assert!(!place.to_string_lossy().starts_with(r"\\?\"), "{place:?}");
    }
}

/// On Windows a place longer than 260 characters is named with `\\?\`, its
/// root without: it is still under it.
#[test]
fn a_very_deep_file_is_still_under_its_root() {
    let workspace = tempfile::tempdir().unwrap();
    let relative = Path::new(&"d".repeat(120))
        .join("e".repeat(120))
        .join("deep.rs");

    write_workspace_file_atomic_nofollow(workspace.path(), &relative, b"deep", "workspace")
        .unwrap();

    let roots = [workspace.path().to_path_buf()];
    assert_eq!(
        resolve_existing(&roots, Some(&relative)).unwrap().path,
        workspace.path().join(&relative)
    );
    open_file_nofollow(workspace.path(), &relative, "workspace").unwrap();
}

/// A later root that is not there (a project's source on a disk not mounted)
/// grants nothing and breaks nothing: the first root still resolves, and a
/// path under the missing one is outside. A missing first root still fails.
#[test]
fn a_missing_later_root_is_left_out() {
    let first = tempfile::tempdir().unwrap();
    std::fs::write(first.path().join("file.rs"), "fn main() {}\n").unwrap();
    // Beside the first root, never inside it: a path under it must not be
    // allowed by the first root instead.
    let elsewhere = tempfile::tempdir().unwrap();
    let missing = elsewhere.path().join("gone");
    let roots = [first.path().to_path_buf(), missing.clone()];

    let resolved = resolve_existing(&roots, Some(Path::new("file.rs"))).unwrap();
    assert_eq!(resolved.root, first.path());
    assert!(resolve_workspace_candidate(&roots, Path::new("new.rs")).is_ok());

    let error = resolve_workspace_candidate(&roots, &missing.join("x.rs")).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    let error = resolve_existing(&roots, Some(&missing.join("x.rs"))).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);

    assert!(resolve_existing(&[missing, first.path().to_path_buf()], None).is_err());
}

/// A link to a folder as the last part is refused, wherever it points.
#[test]
fn resolve_existing_rejects_a_folder_link_as_the_target() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir(workspace.path().join("real")).unwrap();
    link_folder(
        &workspace.path().join("real"),
        &workspace.path().join("link"),
    );

    let error =
        resolve_existing(&[workspace.path().to_path_buf()], Some(Path::new("link"))).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

// A file link takes a privilege on Windows.
#[cfg(unix)]
#[test]
fn resolve_existing_rejects_symlink_target_even_when_it_points_inside() {
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("real.txt"), "safe").unwrap();
    symlink(
        workspace.path().join("real.txt"),
        workspace.path().join("link.txt"),
    )
    .unwrap();

    let error = resolve_existing(
        &[workspace.path().to_path_buf()],
        Some(Path::new("link.txt")),
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
}

/// `tool_path` places a path as the io tools touch it and the gate judges it:
/// `~` is the home folder, a relative path starts at the first root, and `.`
/// and `..` are folded. Another user's `~` is a name.
#[test]
fn tool_path_places_a_path_as_the_tools_do() {
    let (primary, home) = (Path::new("/work/app"), Path::new("/home/me"));
    let place = |spelled: &str| tool_path(primary, Some(home), Path::new(spelled));
    assert_eq!(place("src/main.rs"), Path::new("/work/app/src/main.rs"));
    assert_eq!(place("../lib/x.rs"), Path::new("/work/lib/x.rs"));
    assert_eq!(place("/tmp/./a/../b.json"), Path::new("/tmp/b.json"));
    assert_eq!(place("~"), home);
    assert_eq!(place("~/notes.md"), Path::new("/home/me/notes.md"));
    assert_eq!(place("~them/x"), Path::new("/work/app/~them/x"));
    assert_eq!(
        tool_path(primary, None, Path::new("~/x")),
        Path::new("/work/app/~/x"),
        "with no home, `~` is a name"
    );
}

/// `ToolSpelling` writes a place as the file tools take it: relative to the
/// primary root under it, `.` for the root, absolute elsewhere, and a first
/// component of `~` is not left to be read as the home folder.
#[test]
fn a_result_names_a_place_as_the_file_tools_take_it() {
    // An absolute path here needs a drive on Windows.
    let drive = if cfg!(windows) { "C:" } else { "" };
    let abs = |path: &str| PathBuf::from(format!("{drive}{path}"));
    let spelled = |path: &str| format!("{drive}{path}");
    let spelling = ToolSpelling::new(&abs("/work/app"));
    assert_eq!(spelling.of(&abs("/work/app/src/a.rs")), "src/a.rs");
    assert_eq!(spelling.of(&abs("/work/app/./src/../b.rs")), "b.rs");
    assert_eq!(spelling.of(&abs("/work/app")), ".");
    assert_eq!(spelling.of(&abs("/work/app/~/x.rs")), "./~/x.rs");
    assert_eq!(spelling.of(&abs("/work/app/~x/y.rs")), "~x/y.rs");
    assert_eq!(
        spelling.of(&abs("/work/other/a.rs")),
        spelled("/work/other/a.rs")
    );
    assert_eq!(
        spelling.of(&abs("/work/application/a.rs")),
        spelled("/work/application/a.rs")
    );
    assert_eq!(spelling.of(&abs("/work")), spelled("/work"));
    // What it writes is what `tool_path` places, back at the same file.
    let home = abs("/home/me");
    for place in ["/work/app/src/a.rs", "/work/app/~/x.rs", "/work/app"] {
        let written = spelling.of(&abs(place));
        assert_eq!(
            tool_path(&abs("/work/app"), Some(&home), Path::new(&written)),
            abs(place),
            "{written}"
        );
    }
}

/// What the model reads has `/` between the parts of a path on every platform;
/// a `\` in a Unix name is part of the name.
#[test]
fn a_path_the_model_reads_is_spelled_with_forward_slashes() {
    assert_eq!(slash_spelled(&Path::new("a").join("b.rs")), "a/b.rs");
    let written = slash_spelled(Path::new(r"C:\Users\me\x"));
    if cfg!(windows) {
        assert_eq!(written, "C:/Users/me/x");
    } else {
        assert_eq!(written, r"C:\Users\me\x");
    }
    // Only `\` works in a verbatim path.
    let verbatim = r"\\?\C:\very\long";
    assert_eq!(slash_spelled(Path::new(verbatim)), verbatim);
}

/// A root has two spellings where a link leads to it (`/var` on macOS): a
/// place is relative to it whichever spelling the root or the place carries.
#[test]
fn a_place_is_relative_to_the_root_in_either_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let real = dunce::canonicalize(dir.path()).unwrap();
    let alias = dir.path().join("alias");
    link_folder(&real, &alias);
    std::fs::create_dir(real.join("sub")).unwrap();
    // The root as the link spells it; a place as the disk names it.
    let by_link = ToolSpelling::new(&alias);
    assert_eq!(by_link.of(&real.join("sub/a.rs")), "sub/a.rs");
    assert_eq!(by_link.of(&alias.join("sub/a.rs")), "sub/a.rs");
    // The root as the disk names it.
    let by_disk = ToolSpelling::new(&real);
    assert_eq!(by_disk.of(&real.join("sub/a.rs")), "sub/a.rs");
    assert_eq!(by_disk.of(&real), ".");
}

/// The anywhere resolvers place a path outside every root where the disk
/// puts it, with its folder as the root, and still refuse a symlink as the
/// last part; the workspace resolvers still refuse it.
#[test]
fn the_anywhere_resolvers_reach_outside_and_refuse_a_last_link() {
    let workspace = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let real = dunce::canonicalize(outside.path()).unwrap();
    std::fs::write(outside.path().join("notes.txt"), "beside").unwrap();
    let roots = [workspace.path().to_path_buf()];
    let notes = outside.path().join("notes.txt");

    let found = resolve_existing_anywhere(&roots, Some(&notes)).unwrap();
    assert_eq!(found.path, real.join("notes.txt"));
    assert_eq!(found.root, real);
    assert!(resolve_existing(&roots, Some(&notes)).is_err());

    // A file to make two folders below an existing one: the existing one is
    // the root, the rest is created below it.
    let deep = outside.path().join("a/b/new.json");
    let placed = resolve_candidate_anywhere(&roots, &deep).unwrap();
    assert_eq!(placed.root, real);
    assert_eq!(placed.path, real.join("a/b/new.json"));
    assert!(resolve_workspace_candidate(&roots, &deep).is_err());
    // An existing file's root is its folder.
    let existing = resolve_candidate_anywhere(&roots, &notes).unwrap();
    assert_eq!(
        (existing.root, existing.path),
        (real.clone(), real.join("notes.txt"))
    );

    // Through a linked folder in the workspace: where the link leads.
    link_folder(outside.path(), &workspace.path().join("linked"));
    let through = resolve_candidate_anywhere(&roots, Path::new("linked/x.txt")).unwrap();
    assert_eq!(through.path, real.join("x.txt"));
    assert!(resolve_workspace_candidate(&roots, Path::new("linked/x.txt")).is_err());

    // A link as the last part is refused, read or write, inside or out.
    let links = [workspace.path(), outside.path()].map(|dir| {
        link_folder(outside.path(), &dir.join("folder-link"));
        dir.join("folder-link")
    });
    // A file link takes a privilege on Windows.
    #[cfg(unix)]
    let links = links
        .into_iter()
        .chain([workspace.path(), outside.path()].map(|dir| {
            symlink(&notes, dir.join("link.txt")).unwrap();
            dir.join("link.txt")
        }));
    for link in links {
        assert!(
            resolve_existing_anywhere(&roots, Some(&link)).is_err(),
            "{link:?}"
        );
        assert!(
            resolve_candidate_anywhere(&roots, &link).is_err(),
            "{link:?}"
        );
    }

    // Inside the workspace they resolve as the workspace resolvers do.
    std::fs::write(workspace.path().join("main.rs"), "").unwrap();
    assert_eq!(
        resolve_existing_anywhere(&roots, Some(Path::new("main.rs"))).unwrap(),
        resolve_existing(&roots, Some(Path::new("main.rs"))).unwrap()
    );
    assert_eq!(
        resolve_candidate_anywhere(&roots, Path::new("src/new.rs")).unwrap(),
        resolve_workspace_candidate(&roots, Path::new("src/new.rs")).unwrap()
    );
}

#[test]
fn a_share_or_a_device_is_told_from_a_drive_by_its_spelling() {
    for place in [
        r"\\server\share\x",
        "//server/share",
        r"/\server\share",
        r"\\?\UNC\server\share",
        r"\\.\pipe\x",
        r"\\.\UNC\server\share",
        r"\??\UNC\server\share",
        "//?/C:/x",
        "//?/C:/../UNC/server/share/x",
        r"\\?\C:\..\UNC\server\share",
        r"\\?\C:\a/../../UNC/server/share",
        r"\\?\C:",
    ] {
        assert!(is_share_or_device(place), "{place}");
    }
    for place in [
        r"C:\x",
        "C:/x",
        r"\\?\C:\x",
        r"\\?\c:\a..b\..x",
        r"\x",
        "/tmp/x",
        "a//b",
        "",
    ] {
        assert!(!is_share_or_device(place), "{place}");
    }
}

#[cfg(windows)]
#[test]
fn a_share_under_a_known_folder_is_one_the_user_reached_already() {
    let known = [PathBuf::from(r"\\server\share\repo")];
    assert!(!is_unasked_share(
        Path::new("//server/share/repo/a.rs"),
        &known
    ));
    assert!(is_unasked_share(Path::new("//server/share/other"), &known));
    assert!(is_unasked_share(Path::new(r"\\evil\share\x"), &known));
    assert!(!is_unasked_share(Path::new(r"C:\x"), &known));
}
