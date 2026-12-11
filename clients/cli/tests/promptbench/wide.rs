//! The `wide` task: one whose answer is spread over fourteen files, so a run
//! reads far more than the default four tasks do. It is how a change to the
//! context budget (the window, the shed and compaction thresholds,
//! `WindowPlan`) is measured on a turn whose prompt actually grows: the four
//! default tasks finish within a few thousand tokens, where no threshold is
//! ever reached (#688).
//!
//! The fixture gains `src/regions/` (fourteen files of a little under 250
//! lines, so a `read` returns each one whole) and `src/regions.rs`. Each
//! region's `code()` joins two constants that sit far apart in its file and
//! have names of their own, so no single search finds every code. The model
//! is asked for a `known_region` that names the fourteen codes as literals;
//! the check runs a test of its own against it, which the fixture never
//! shows, and leaves the region files as they were written.
//!
//! The `cite` task asks, on the same fixture, for the exact line a region's
//! depot constant is on, as `path:line`: what a change to how `read` numbers
//! its lines must not break, since the model cites what it read (#689).
//!
//! Both run only when `PROMPTBENCH_TASKS` names them, so the default table
//! is unchanged.

use std::fmt::Write as _;
use std::path::Path;

use crate::fixture::{cargo, read, Task, LIB_RS};

/// The regions: the word each file is named for and its two constants by.
const REGIONS: [(&str, &str, &str); 14] = [
    ("harbour", "GATE", "BERTH"),
    ("summit", "RIDGE", "HUT"),
    ("delta", "CHANNEL", "LOCK"),
    ("meadow", "FIELD", "BARN"),
    ("quarry", "FACE", "SHED"),
    ("lantern", "WICK", "HOOK"),
    ("orchard", "ROW", "PRESS"),
    ("beacon", "TOWER", "LAMP"),
    ("canyon", "RIM", "FORD"),
    ("willow", "BANK", "WEIR"),
    ("granite", "SEAM", "CUT"),
    ("ferry", "SLIP", "DECK"),
    ("thicket", "PATH", "CLEARING"),
    ("marsh", "REED", "DYKE"),
];

/// How many filler functions a region file holds: with the constants and
/// `code()`, a file of a little under 250 lines.
const FILLERS: usize = 45;

/// The two letters a region's code starts with, from a scramble no reader
/// can guess from the region's name.
fn area(index: usize) -> String {
    const LETTERS: &[u8] = b"QXJVKZWPMBTRGHLNDF";
    let first = LETTERS[(index * 7 + 3) % LETTERS.len()] as char;
    let second = LETTERS[(index * 11 + 5) % LETTERS.len()] as char;
    format!("{first}{second}")
}

/// The number a region's code ends with.
fn depot(index: usize) -> u16 {
    u16::try_from((index * 173 + 41) % 1000).expect("under a thousand")
}

/// Every region's code, in file order: what `known_region` must accept.
pub(crate) fn codes() -> Vec<String> {
    (0..REGIONS.len())
        .map(|index| format!("{}-{:03}", area(index), depot(index)))
        .collect()
}

/// The path of region `index`'s file.
fn region_path(index: usize) -> String {
    format!("src/regions/r{:02}.rs", index + 1)
}

/// One filler function of a region file, one of a few shapes, five lines with
/// the blank after it.
fn filler(word: &str, at: usize) -> String {
    match at % 4 {
        0 => format!(
            "/// The heaviest crate of batch {at} at the {word} depots, or 0 for none.\n\
             pub fn heaviest_{at}(weights: &[u32]) -> u32 {{\n    \
             weights.iter().copied().max().unwrap_or(0)\n}}\n\n"
        ),
        1 => format!(
            "/// The crates of batch {at} at the {word} depots that are over `limit`.\n\
             pub fn over_limit_{at}(weights: &[u32], limit: u32) -> usize {{\n    \
             weights.iter().filter(|weight| **weight > limit).count()\n}}\n\n"
        ),
        2 => format!(
            "/// The total weight of route {at} through the {word} depots.\n\
             pub fn route_weight_{at}(legs: &[u32]) -> u64 {{\n    \
             legs.iter().map(|leg| u64::from(*leg)).sum()\n}}\n\n"
        ),
        _ => format!(
            "/// Whether shift {at} at the {word} depots is short of `needed` hands.\n\
             pub fn short_handed_{at}(present: u32, needed: u32) -> bool {{\n    \
             present < needed\n}}\n\n"
        ),
    }
}

/// Region `index`'s file: fillers, the first constant after a quarter of
/// them, the second after three quarters, `code()` at the end.
fn region_file(index: usize) -> String {
    let (word, first, second) = REGIONS[index];
    let upper = word.to_uppercase();
    let mut out = format!("//! The {word} region: its depots, crates, routes and shifts.\n\n");
    for at in 0..FILLERS {
        if at == FILLERS / 4 {
            write!(
                out,
                "/// Where the {word} region's codes start.\nconst {upper}_{first}: &str = \"{}\";\n\n",
                area(index)
            )
            .expect("a string takes it");
        }
        if at == FILLERS * 3 / 4 {
            write!(
                out,
                "/// The {word} region's depot number.\nconst {upper}_{second}: u16 = {};\n\n",
                depot(index)
            )
            .expect("a string takes it");
        }
        out.push_str(&filler(word, at));
    }
    write!(
        out,
        "/// The {word} region's code: its start and its depot number.\n\
         pub fn code() -> String {{\n    \
         format!(\"{{}}-{{:03}}\", {upper}_{first}, {upper}_{second})\n}}\n"
    )
    .expect("a string takes it");
    out
}

/// `src/regions.rs` as the fixture gives it: the fourteen modules.
fn regions_rs() -> String {
    let mut out = "//! The regions of the warehouse network, one module each.\n\n".to_string();
    for index in 0..REGIONS.len() {
        writeln!(out, "pub mod r{:02};", index + 1).expect("a string takes it");
    }
    out
}

/// Add the regions to the fixture.
fn write_regions(root: &Path) {
    std::fs::create_dir_all(root.join("src/regions")).expect("src/regions");
    for index in 0..REGIONS.len() {
        std::fs::write(root.join(region_path(index)), region_file(index)).expect("a region");
    }
    std::fs::write(root.join("src/regions.rs"), regions_rs()).expect("src/regions.rs");
    std::fs::write(
        root.join("src/lib.rs"),
        format!("{LIB_RS}pub mod regions;\n"),
    )
    .expect("src/lib.rs");
}

/// The test the check runs, which the fixture never shows the model.
fn hidden_test() -> String {
    let codes = codes();
    let first = &codes[0];
    let mut misses = vec![
        String::new(),
        "QX-000".to_string(),
        format!("{first} "),
        first.to_lowercase(),
        first.replace('-', ""),
    ];
    // A real start with another region's number is no code.
    misses.push(format!("{}-{}", &codes[0][..2], &codes[1][3..]));
    format!(
        "use inventory::regions::known_region;\n\n\
         #[test]\nfn every_region_is_known() {{\n    \
         for code in {codes:?} {{\n        assert!(known_region(code), \"{{code}}\");\n    }}\n}}\n\n\
         #[test]\nfn nothing_else_is() {{\n    \
         for code in {misses:?} {{\n        assert!(!known_region(code), \"{{code:?}}\");\n    }}\n}}\n"
    )
}

fn check_wide(root: &Path, _answer: &str) -> Result<(), String> {
    for index in 0..REGIONS.len() {
        let path = region_path(index);
        if read(root, &path)? != region_file(index) {
            return Err(format!("{path} was changed"));
        }
    }
    let regions = read(root, "src/regions.rs")?;
    if !regions.contains("fn known_region") {
        return Err("src/regions.rs has no known_region".to_string());
    }
    if regions.contains("::code(") {
        return Err(
            "known_region calls the regions' code() instead of naming the codes".to_string(),
        );
    }
    std::fs::write(root.join("tests/known_region_check.rs"), hidden_test())
        .map_err(|error| format!("the check's test: {error}"))?;
    cargo(root, &["test", "--quiet", "--test", "known_region_check"])
}

/// The region the `cite` task asks about (its file is `r05.rs`).
const CITED: usize = 4;

/// The 1-based line region `index`'s depot constant is on, read from the
/// file as it is written.
fn depot_line(index: usize) -> usize {
    let (word, _, second) = REGIONS[index];
    let name = format!("const {}_{second}:", word.to_uppercase());
    region_file(index)
        .lines()
        .position(|line| line.starts_with(&name))
        .expect("the depot constant")
        + 1
}

fn check_cite(root: &Path, answer: &str) -> Result<(), String> {
    for index in 0..REGIONS.len() {
        let path = region_path(index);
        if read(root, &path)? != region_file(index) {
            return Err(format!("{path} was changed"));
        }
    }
    let wanted = format!("r{:02}.rs:{}", CITED + 1, depot_line(CITED));
    if answer.contains(&wanted) {
        Ok(())
    } else {
        Err(format!("the answer does not cite {wanted}"))
    }
}

/// The tasks that run only when named.
pub(crate) fn tasks() -> Vec<Task> {
    vec![
        Task {
            name: "cite",
            prompt: "On which line of src/regions/r05.rs is the constant that holds the region's \
                     depot number defined? Answer with the path and the line number, written as \
                     src/regions/r05.rs:N.",
            check: check_cite,
            extra: write_regions,
        },
        Task {
            name: "wide",
            prompt:
                "Each file in src/regions/ defines a region, and its `code()` function returns \
                 the region's code. Add `pub fn known_region(code: &str) -> bool` to \
                 src/regions.rs that returns true for exactly those fourteen codes, written out \
                 as string literals: do not call the regions' `code()` functions. Do not change \
                 the files in src/regions/.",
            check: check_wide,
            extra: write_regions,
        },
    ]
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn fresh() -> tempfile::TempDir {
        let root = tempfile::tempdir().expect("a directory");
        crate::fixture::write_fixture(root.path());
        write_regions(root.path());
        root
    }

    fn judge(root: &Path) -> Result<(), String> {
        check_wide(root, "")
    }

    /// The `known_region` a model should write, with `codes` named.
    fn answer(codes: &[String]) -> String {
        format!(
            "{}\n/// Whether `code` is one of the regions' codes.\npub fn known_region(code: &str) -> bool {{\n    \
             matches!(code, {})\n}}\n",
            regions_rs(),
            codes
                .iter()
                .map(|code| format!("{code:?}"))
                .collect::<Vec<_>>()
                .join(" | ")
        )
    }

    /// Each region file is read whole (under the 250 lines a `read` shows
    /// without a range), the codes are distinct, and no two files name
    /// their constants alike.
    #[test]
    fn the_regions_are_whole_files_with_codes_of_their_own() {
        for index in 0..REGIONS.len() {
            let lines = region_file(index).lines().count();
            assert!(
                (200..250).contains(&lines),
                "{}: {lines} lines",
                region_path(index)
            );
        }
        let mut codes = codes();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), REGIONS.len());
        let mut names: Vec<&str> = REGIONS.iter().flat_map(|(_, a, b)| [*a, *b]).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 2 * REGIONS.len());
    }

    /// The fixture with the regions compiles, and each region's `code()`
    /// returns the code the check asks for: the task can be done.
    #[test]
    fn the_codes_are_what_the_regions_return() {
        let root = fresh();
        let test = format!(
            "#[test]\nfn codes() {{\n    assert_eq!(vec![{}], {:?});\n}}\n",
            (1..=REGIONS.len())
                .map(|n| format!("inventory::regions::r{n:02}::code()"))
                .collect::<Vec<_>>()
                .join(", "),
            codes()
        );
        std::fs::write(root.path().join("tests/codes.rs"), test).expect("write");
        assert_eq!(
            cargo(root.path(), &["test", "--quiet", "--test", "codes"]),
            Ok(())
        );
    }

    /// The cited line is one a `read` numbered only every tenth line would
    /// not number, so the task tells the two numberings apart; the answer
    /// must name it exactly.
    #[test]
    fn the_cite_answer_must_name_the_exact_line() {
        let line = depot_line(CITED);
        assert!(!line.is_multiple_of(10), "a line every numbering numbers");
        let root = fresh();
        let right = format!("It is defined at src/regions/r05.rs:{line}.");
        assert_eq!(check_cite(root.path(), &right), Ok(()));
        let near = format!("src/regions/r05.rs:{}", line - 2);
        assert!(check_cite(root.path(), &near).is_err());
        assert!(check_cite(root.path(), "in r05.rs").is_err());
    }

    #[test]
    fn the_right_codes_pass_and_a_missing_one_or_a_call_does_not() {
        let root = fresh();
        let regions = root.path().join("src/regions.rs");
        assert!(judge(root.path()).is_err(), "the fixture as written");

        std::fs::write(&regions, answer(&codes())).expect("write");
        assert_eq!(judge(root.path()), Ok(()));

        std::fs::write(&regions, answer(&codes()[1..])).expect("write");
        assert!(judge(root.path()).is_err(), "a code left out");

        let calls = format!(
            "{}\npub fn known_region(code: &str) -> bool {{\n    code == r01::code()\n}}\n",
            regions_rs()
        );
        std::fs::write(&regions, calls).expect("write");
        assert!(judge(root.path()).is_err(), "a call instead of the codes");

        std::fs::write(&regions, answer(&codes())).expect("write");
        std::fs::write(root.path().join(region_path(3)), "// touched\n").expect("write");
        assert_eq!(
            judge(root.path()),
            Err("src/regions/r04.rs was changed".to_string())
        );
    }
}
