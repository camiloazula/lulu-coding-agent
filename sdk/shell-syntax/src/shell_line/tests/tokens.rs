//! The tokenizer on a table of lines: for each kind of character it reads
//! (each quote, a backtick, `$(`, `${`, `#`, `((`, each operator, inside
//! `[[ ]]` and outside, a heredoc, a line it does not model), the tokens,
//! whether a construct is not modelled, each word's spelling and the
//! descriptor written in front of a redirect, as today.

use super::super::tokenize_raw;

/// `(what the line holds, the line, what it is tokenized to)`.
const CASES: &[(&str, &str, &str)] = &[
    (
        "single quotes",
        "echo 'a b' c",
        "[Word(\"echo\"), Word(\"a b\"), Word(\"c\")] false [\"echo\", \"'a b'\", \
        \"c\"] []",
    ),
    (
        "double quotes",
        "echo \"a $x b\" c",
        "[Word(\"echo\"), Word(\"a $x b\"), Word(\"c\")] false [\"echo\", \
        \"\\\"a $x b\\\"\", \"c\"] []",
    ),
    (
        "a backslash",
        "echo a\\ b \\> c",
        "[Word(\"echo\"), Word(\"a b\"), Word(\">\"), Word(\"c\")] false [\"echo\", \
        \"a\\\\ b\", \"\\\\>\", \"c\"] []",
    ),
    (
        "ANSI-C quotes",
        "echo $'x\\ny'",
        "[Word(\"echo\"), Word(\"xny\")] true [\"echo\", \"$'x\\\\ny'\"] []",
    ),
    (
        "a quote left open",
        "echo \"abc",
        "[Word(\"echo\"), Word(\"abc\")] false [\"echo\", \"\\\"abc\"] []",
    ),
    (
        "a backtick",
        "echo `date +%s` > f",
        "[Word(\"echo\"), Word(\"`date\"), Word(\"+%s`\"), Op(\">\"), \
        Word(\"f\")] true [\"echo\", \"`date\", \"+%s`\", \"f\"] []",
    ),
    (
        "a command substitution",
        "echo $(ls -l | wc -l) > f",
        "[Word(\"echo\"), Word(\"$\"), Op(\"(\"), Word(\"ls\"), Word(\"-l\"), Op(\"|\"), \
        Word(\"wc\"), Word(\"-l\"), Op(\")\"), Op(\">\"), Word(\"f\")] true [\"echo\", \
        \"$\", \"ls\", \"-l\", \"wc\", \"-l\", \"f\"] []",
    ),
    (
        "a nested substitution",
        "echo \"$(cat \"$(pwd)/x\")\"",
        "[Word(\"echo\"), Word(\"$(cat $\"), Op(\"(\"), Word(\"pwd\"), Op(\")\"), \
        Word(\"/x)\")] true [\"echo\", \"\\\"$(cat \\\"$\", \"pwd\", \"/x\\\")\\\"\"] []",
    ),
    (
        "a parameter expansion",
        "echo ${HOME}/x ${y:-a b}",
        "[Word(\"echo\"), Word(\"${HOME}/x\"), Word(\"${y:-a\"), \
        Word(\"b}\")] false [\"echo\", \"${HOME}/x\", \"${y:-a\", \"b}\"] []",
    ),
    (
        "an arithmetic expansion",
        "echo $((1 + 2)) > f",
        "[Word(\"echo\"), Word(\"$((1 + 2))\"), Op(\">\"), Word(\"f\")] true [\"echo\", \
        \"$((1 + 2))\", \"f\"] []",
    ),
    (
        "an arithmetic command",
        "(( x = 1 )) && y",
        "[Word(\"(( x = 1 ))\"), Op(\"&&\"), Word(\"y\")] true [\"(( x = 1 ))\", \
        \"y\"] []",
    ),
    (
        "a comment at a word's start",
        "echo a # b > f",
        "[Word(\"echo\"), Word(\"a\")] false [\"echo\", \"a\"] []",
    ),
    (
        "a # inside a word",
        "echo a#b > f",
        "[Word(\"echo\"), Word(\"a#b\"), Op(\">\"), Word(\"f\")] false [\"echo\", \
        \"a#b\", \"f\"] []",
    ),
    (
        "a semicolon",
        "a; b",
        "[Word(\"a\"), Op(\";\"), Word(\"b\")] false [\"a\", \"b\"] []",
    ),
    (
        "a newline",
        "a\nb",
        "[Word(\"a\"), Op(\"\\n\"), Word(\"b\")] false [\"a\", \"b\"] []",
    ),
    (
        "a subshell",
        "(cd d && make) > log",
        "[Op(\"(\"), Word(\"cd\"), Word(\"d\"), Op(\"&&\"), Word(\"make\"), Op(\")\"), \
        Op(\">\"), Word(\"log\")] false [\"cd\", \"d\", \"make\", \"log\"] []",
    ),
    (
        "a pipe",
        "a | b",
        "[Word(\"a\"), Op(\"|\"), Word(\"b\")] false [\"a\", \"b\"] []",
    ),
    (
        "a pipe of both streams",
        "a |& b",
        "[Word(\"a\"), Op(\"|&\"), Word(\"b\")] false [\"a\", \"b\"] []",
    ),
    (
        "and, or",
        "a && b || c",
        "[Word(\"a\"), Op(\"&&\"), Word(\"b\"), Op(\"||\"), Word(\"c\")] false [\"a\", \
        \"b\", \"c\"] []",
    ),
    (
        "a background job",
        "a & b",
        "[Word(\"a\"), Op(\"&\"), Word(\"b\")] false [\"a\", \"b\"] []",
    ),
    (
        "an input",
        "a < in",
        "[Word(\"a\"), Op(\"<\"), Word(\"in\")] false [\"a\", \"in\"] []",
    ),
    (
        "an output",
        "a > out",
        "[Word(\"a\"), Op(\">\"), Word(\"out\")] false [\"a\", \"out\"] []",
    ),
    (
        "an append",
        "a >> out",
        "[Word(\"a\"), Op(\">>\"), Word(\"out\")] false [\"a\", \"out\"] []",
    ),
    (
        "a clobber",
        "a >| out",
        "[Word(\"a\"), Op(\">|\"), Word(\"out\")] false [\"a\", \"out\"] []",
    ),
    (
        "both streams",
        "a &> out",
        "[Word(\"a\"), Op(\"&>\"), Word(\"out\")] false [\"a\", \"out\"] []",
    ),
    (
        "both streams appended",
        "a &>> out",
        "[Word(\"a\"), Op(\"&>>\"), Word(\"out\")] false [\"a\", \"out\"] []",
    ),
    (
        "a descriptor moved",
        "a 2>&1",
        "[Word(\"a\"), Op(\">&\"), Word(\"1\")] false [\"a\", \"1\"] [(1, \"2\")]",
    ),
    (
        "a descriptor closed",
        "a 3>&-",
        "[Word(\"a\"), Op(\">&\"), Word(\"-\")] false [\"a\", \"-\"] [(1, \"3\")]",
    ),
    (
        "a descriptor before an output",
        "a 2> err",
        "[Word(\"a\"), Op(\">\"), Word(\"err\")] false [\"a\", \"err\"] [(1, \"2\")]",
    ),
    (
        "read and write",
        "a <> f",
        "[Word(\"a\"), Op(\"<>\"), Word(\"f\")] true [\"a\", \"f\"] []",
    ),
    (
        "a here-string",
        "a <<< word",
        "[Word(\"a\"), Op(\"<<<\"), Word(\"word\")] false [\"a\", \"word\"] []",
    ),
    (
        "a redirect to a process",
        "a > >(tee f)",
        "[Word(\"a\"), Op(\">\"), Op(\">\"), Op(\"(\"), Word(\"tee\"), Word(\"f\"), \
        Op(\")\")] false [\"a\", \"tee\", \"f\"] []",
    ),
    (
        "a comparison in a test",
        "[[ a > b ]] && c > f",
        "[Word(\"[[\"), Word(\"a\"), Word(\">\"), Word(\"b\"), Word(\"]]\"), Op(\"&&\"), \
        Word(\"c\"), Op(\">\"), Word(\"f\")] false [\"[[\", \"a\", \">\", \"b\", \
        \"]]\", \"c\", \"f\"] []",
    ),
    (
        "a test after a keyword",
        "if [[ a < b ]]; then c; fi",
        "[Word(\"if\"), Word(\"[[\"), Word(\"a\"), Word(\"<\"), Word(\"b\"), \
        Word(\"]]\"), Op(\";\"), Word(\"then\"), Word(\"c\"), Op(\";\"), \
        Word(\"fi\")] false [\"if\", \"[[\", \"a\", \"<\", \"b\", \"]]\", \"then\", \
        \"c\", \"fi\"] []",
    ),
    (
        "a > outside a test",
        "x=[[ > f",
        "[Word(\"x=[[\"), Op(\">\"), Word(\"f\")] false [\"x=[[\", \"f\"] []",
    ),
    (
        "a heredoc",
        "cat <<EOF > f\nbody > g\nEOF\necho done",
        "[Word(\"cat\"), Op(\"<<\"), Word(\"EOF\"), Op(\">\"), Word(\"f\"), Op(\"\\n\"), \
        Op(\"\\n\"), Word(\"echo\"), Word(\"done\")] false [\"cat\", \"EOF\", \"f\", \
        \"echo\", \"done\"] []",
    ),
    (
        "a quoted heredoc that strips tabs",
        "cat <<-'X'\n\tbody\n\tX\nnext",
        "[Word(\"cat\"), Op(\"<<-\"), Word(\"X\"), Op(\"\\n\"), Op(\"\\n\"), \
        Word(\"next\")] false [\"cat\", \"'X'\", \"next\"] []",
    ),
    (
        "a << in arithmetic",
        "echo $((1 << 2))",
        "[Word(\"echo\"), Word(\"$((1 << 2))\")] true [\"echo\", \"$((1 << 2))\"] []",
    ),
    (
        "an assignment before a command",
        "A=1 B='x y' cmd arg",
        "[Word(\"A=1\"), Word(\"B=x y\"), Word(\"cmd\"), Word(\"arg\")] false [\"A=1\", \
        \"B='x y'\", \"cmd\", \"arg\"] []",
    ),
    (
        "a function definition",
        "f() { echo hi; }",
        "[Word(\"f\"), Op(\"(\"), Op(\")\"), Word(\"{\"), Word(\"echo\"), Word(\"hi\"), \
        Op(\";\"), Word(\"}\")] false [\"f\", \"{\", \"echo\", \"hi\", \"}\"] []",
    ),
];

#[test]
fn every_kind_of_character_is_tokenized_as_today() {
    for (name, line, expected) in CASES {
        let (tokens, unmodelled, raws, fds) = tokenize_raw(line);
        let read = format!("{tokens:?} {unmodelled} {raws:?} {fds:?}");
        assert_eq!(read, *expected, "{name}");
    }
}
