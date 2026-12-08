use super::*;

fn run(exe: &Path, results: &Path, name: &str, args: &[&str], exit: i32, expected: &str) -> String {
    let text = child(
        Command::new(exe)
            .args(args)
            .current_dir(exe.parent().unwrap()),
        results,
        name,
        exit,
    );
    contains(&text, &[expected]);
    text
}

fn balanced(text: &str) {
    let pattern =
        Regex::new(r"Rust global allocator via Delphi: allocs=(\d+) deallocs=(\d+) reallocs=(\d+)")
            .unwrap();
    let counts = pattern
        .captures(text)
        .expect("Missing allocator accounting");
    assert!(counts[1].parse::<u64>().unwrap() > 0);
    assert_eq!(&counts[1], &counts[2]);
}

pub(super) fn gate(exe: &Path, results: &Path, allocator: bool) {
    for (name, args, expected) in [
        (
            "single",
            vec![],
            "PASS single normal=1 panic=1 guard_drops=1 payload_drops=1 panicking=false",
        ),
        (
            "repeat",
            vec!["--repeat"],
            "PASS repeat=20 panic=10 normal=10 guard_drops=10 payload_drops=10 panicking=false",
        ),
        (
            "diagnostic-repeat",
            vec!["--diag-repeat"],
            "PASS diagnostic repeat normal_between=1 stale_diagnostic=false guard_drops=2 payload_drops=0 panicking=false",
        ),
    ] {
        let text = run(exe, results, name, &args, 0, expected);
        if allocator {
            balanced(&text);
        }
    }
    for (name, exit, expected) in [
        ("result", 21, "result=-999 expected=-998"),
        ("guard", 22, "guard drops=1 expected=0"),
        ("payload", 23, "payload drops=1 expected=0"),
        ("state", 24, "thread::panicking state mismatch"),
    ] {
        run(
            exe,
            results,
            &format!("control-{name}"),
            &[&format!("--control-{name}")],
            exit,
            expected,
        );
    }
    let opaque = "<non-string panic payload>".len();
    let unicode = "unicode diagnostic ☃".len();
    for (name, status, written, required) in [
        (
            "static",
            1,
            "static diagnostic".len(),
            "static diagnostic".len(),
        ),
        (
            "owned",
            1,
            "owned diagnostic".len(),
            "owned diagnostic".len(),
        ),
        ("opaque", 3, opaque, opaque),
        ("opaque-small", 2, 4, opaque),
        ("unicode", 1, unicode, unicode),
        ("nul", 1, "embedded\0nul".len(), "embedded\0nul".len()),
        (
            "exact",
            1,
            "owned diagnostic".len(),
            "owned diagnostic".len(),
        ),
        ("small", 2, 4, "owned diagnostic".len()),
        ("zero", 2, 0, unicode),
        ("unicode-small", 2, 19, unicode),
    ] {
        let mode = format!("--diag-{name}");
        let text = run(
            exe,
            results,
            &format!("diagnostic-{name}"),
            &[&mode],
            0,
            &format!(
                "PASS diagnostic case={mode} status={status} written={written} required={required}"
            ),
        );
        if allocator && name == "static" {
            balanced(&text);
        }
    }
    for (name, exit, expected) in [
        ("text", 31, "diagnostic text mismatch"),
        ("length", 32, "diagnostic lengths/status mismatch"),
        ("translation", 33, "diagnostic translation control"),
        ("finally", 34, "diagnostic finally did not run"),
        ("cleanup", 35, "diagnostic payload cleanup mismatch"),
        ("state", 36, "diagnostic state control"),
    ] {
        run(
            exe,
            results,
            &format!("diagnostic-control-{name}"),
            &[&format!("--diag-control-{name}")],
            exit,
            &format!("FAIL {expected}"),
        );
    }
}
