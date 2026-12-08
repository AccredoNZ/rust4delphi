use std::{collections::BTreeSet, fs};

fn check(undefined: &str, bindings: &str) -> (usize, usize, Vec<String>) {
    let needed = undefined
        .lines()
        .filter_map(|line| line.split_whitespace().last())
        .filter(|word| word.starts_with("__imp_"))
        .collect::<BTreeSet<_>>();
    let present = bindings
        .lines()
        .filter_map(|line| line.trim_start().split_once(':'))
        .filter(|(_, declaration)| {
            let declaration = declaration.trim_start();
            declaration
                .get(..7)
                .is_some_and(|word| word.eq_ignore_ascii_case("Pointer"))
                && declaration[7..].trim_start().starts_with(';')
        })
        .map(|(name, _)| name.trim_end())
        .filter(|name| {
            name.starts_with("__imp_")
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        .collect::<BTreeSet<_>>();
    let missing = needed
        .difference(&present)
        .map(|name| (*name).to_owned())
        .collect::<Vec<_>>();
    (needed.len(), present.len(), missing)
}

pub(super) fn validate(undefined_path: &str, bindings_path: &str) -> Result<(), String> {
    let undefined = fs::read_to_string(undefined_path).map_err(|error| error.to_string())?;
    let bindings = fs::read_to_string(bindings_path).map_err(|error| error.to_string())?;
    let (needed, present, missing) = check(&undefined, &bindings);
    println!(
        "undefined_imports={needed} bindings={present} missing={}",
        missing.len()
    );
    if missing.is_empty() {
        Ok(())
    } else {
        Err(missing.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn assignments_do_not_replace_import_declarations() {
        assert_eq!(
            check(
                " U __imp_A\n U __imp_B\n U __imp_A",
                "  __imp_A: Pointer;\n  __imp_B := GetProcAddress(Module, 'B');\n"
            ),
            (2, 1, vec!["__imp_B".to_owned()])
        );
    }
}
