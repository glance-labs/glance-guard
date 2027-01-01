use super::*;

#[test]
fn every_quote_opens_a_string_and_a_short_one_hides_no_path() {
    fn texts(code: &str) -> Vec<&str> {
        quoted(code).map(|quoted| quoted.text).collect()
    }
    assert_eq!(texts("x='x'; open('.mcp.json')"), ["; open(", ".mcp.json"]);
    assert_eq!(texts("open(\"a.md')"), ["a.md"]);
    assert_eq!(texts("'a' 'ab\nc' 'unclosed"), [""; 0]);
    let (longest, longer) = ("é".repeat(300), "é".repeat(301));
    assert_eq!(texts(&format!("'{longest}'")), [longest.as_str()]);
    assert_eq!(texts(&format!("'{longer}'")), [""; 0]);
    // Two UTF-16 units each.
    assert_eq!(texts(&format!("'{}'", "😀".repeat(151))), [""; 0]);
    assert_eq!(quoted(&"'ab".repeat(9_000)).count(), 5_001);
}

#[test]
fn paired_quotes_take_turns() {
    let texts = |code| paired(code).collect::<Vec<_>>();
    assert_eq!(texts("f('ab', 'cd')"), ["ab", "cd"]);
    // One character is too short to pair, so its closing quote opens the next.
    assert_eq!(texts("f('a', 'cd')"), [", "]);
    assert_eq!(texts("'ab'cd'ef'"), ["ab", "ef"]);
}

#[test]
fn the_argument_of_a_call_that_takes_a_folder_is_marked() {
    let taken = |code: &str| quoted(code).find(|q| q.text == "/opt").map(|q| q.is_taken);
    assert_eq!(taken("shutil.rmtree('/opt')"), Some(true));
    assert_eq!(taken("fs.rmSync ( \"/opt\", {})"), Some(true));
    assert_eq!(taken("os.path.join('/opt', 'a')"), Some(false));
    assert_eq!(taken("rmtree(x, '/opt')"), Some(false));
}

#[test]
fn code_that_writes_is_told_from_code_that_reads() {
    for code in [
        "open(x)",
        "File.write(x)",
        "file_put_contents(x, y)",
        "Deno.writeTextFileSync(x, y)",
        "Deno.writeTextFile(x, y)",
        "fs.appendFileSync(x, y)",
        "Path(x).write_bytes(y)",
        "Bun.write(x, y)",
        "f(x, 'w')",
        "f(x, \"a+\")",
        "a.replace(b)",
    ] {
        assert!(writes(code), "{code}");
    }
    for code in [
        "print(x)",
        "reopened",
        "f('wa')",
        "f('r')",
        "file_get_contents(x)",
        "Deno.readTextFileSync(x)",
        "Bun.file(x).text()",
    ] {
        assert!(!writes(code), "{code}");
    }
    assert!(takes_folders("fs.renameSync(a, b)") && !takes_folders("os.remove(a)"));
    for code in ["os.chdir(x)", "process.CHDIR(x)", "system('cd x')"] {
        assert!(changes_dir(code), "{code}");
    }
    assert!(!changes_dir("abcd x") && !changes_dir("cd()"));
}
