//! Validation of untrusted archive paths. The rules are the same on every
//! platform so that an archive is accepted or rejected consistently.

use std::collections::HashSet;

use unicode_normalization::UnicodeNormalization;

use crate::{Error, Result, manifest::Limits};

fn is_reserved(component: &str) -> bool {
    let base = component
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    if matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    ["COM", "LPT"].iter().any(|p| {
        base.strip_prefix(p).is_some_and(|n| {
            let mut c = n.chars();
            matches!(
                (c.next(), c.next()),
                (Some('1'..='9' | '¹' | '²' | '³'), None)
            )
        })
    })
}

/// True if `path` is a relative, forward-slash path that is legal on Windows.
pub fn is_safe(path: &str, limits: &Limits) -> bool {
    if path.is_empty() || path.chars().count() > limits.path_length {
        return false;
    }
    if path
        .chars()
        .any(|c| c.is_control() || r#"<>:"|?*\"#.contains(c))
    {
        return false;
    }
    let parts: Vec<&str> = path.split('/').collect();
    parts.len() <= limits.depth
        && parts.iter().all(|p| {
            !p.is_empty()
                && !p.ends_with(['.', ' '])
                && !p.starts_with(' ')
                && p.encode_utf16().count() <= 255
                && !is_reserved(p)
        })
}

/// Comparison key under which two names could collide on a case-insensitive
/// or normalising filesystem.
pub fn key(path: &str) -> String {
    path.nfc()
        .collect::<String>()
        .to_uppercase()
        .to_lowercase()
        .nfc()
        .collect()
}

/// Returns a description of the first duplicate or file/folder conflict.
pub fn find_collision<'a>(files: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut keys = HashSet::new();
    for f in files {
        if !keys.insert(key(f)) {
            return Some(format!("duplicate or colliding path {f:?}"));
        }
    }
    keys.iter()
        .find(|k| k.match_indices('/').any(|(i, _)| keys.contains(&k[..i])))
        .map(|k| format!("a parent of {k:?} is also a file"))
}

/// Checks the files and folders of a save before anything is created. Paths are
/// relative to the save folder.
pub fn check_paths<'a>(
    files: impl IntoIterator<Item = &'a str>,
    dirs: impl IntoIterator<Item = &'a str>,
    limits: &Limits,
) -> Result<()> {
    let files: Vec<&str> = files.into_iter().collect();
    let dirs: Vec<&str> = dirs.into_iter().collect();
    for p in files.iter().chain(&dirs) {
        // The first is SaveBridge's own data. The second is not restored,
        // because older archives describe the game there.
        let first = key(p.split('/').next().unwrap_or(p));
        let own = first == ".savebridge" || first == "title_name";
        if own || !is_safe(p, limits) {
            return Err(Error::Archive(format!("unsafe path {p:?}")));
        }
    }
    let keys: HashSet<String> = files.iter().map(|f| key(f)).collect();
    let file_as_folder = dirs.iter().find(|d| {
        let d = format!("{}/", key(d));
        d.match_indices('/').any(|(i, _)| keys.contains(&d[..i]))
    });
    if let Some(d) = file_as_folder {
        return Err(Error::Archive(format!("{d:?} is both a file and a folder")));
    }
    find_collision(files).map_or(Ok(()), |problem| Err(Error::Archive(problem)))
}

/// The part of `path` below `root`, compared by collision key.
pub fn strip_root<'a>(path: &'a str, root: &str) -> Option<&'a str> {
    let depth = root.split('/').count();
    let (split, _) = path.match_indices('/').nth(depth - 1)?;
    (key(&path[..split]) == key(root)).then(|| &path[split + 1..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_names() {
        let limits = Limits::default();
        for bad in [
            "",
            "/abs",
            "../x",
            "a/../b",
            "a//b",
            "a/",
            ".",
            "a\\b",
            "C:/x",
            "file:stream",
            "CON",
            "sub/aux.txt",
            "COM1",
            "lpt9.log",
            "COM¹",
            "NUL .txt",
            "trailing.",
            "trailing ",
            " lead",
            "nul\0",
            "tab\t",
            "a?b",
        ] {
            assert!(!is_safe(bad, &limits), "{bad:?} must be rejected");
        }
        assert!(!is_safe(&"a".repeat(241), &limits));
        assert!(!is_safe(&["a"; 33].join("/"), &limits));
        for good in [
            "save.dat",
            "sub/x.bin",
            ".hidden",
            "COM10",
            "console",
            "日本/ñ.sav",
        ] {
            assert!(is_safe(good, &limits), "{good:?} must be accepted");
        }
    }

    #[test]
    fn detects_collisions() {
        assert!(find_collision(["a", "A"]).is_some());
        assert!(find_collision(["é", "e\u{301}"]).is_some());
        assert!(find_collision(["a", "A/b"]).is_some());
        assert!(find_collision(["a/b", "a/c", "ab"]).is_none());
    }

    #[test]
    fn strips_roots() {
        assert_eq!(strip_root("temp/01AB/x/y", "temp/01ab"), Some("x/y"));
        assert_eq!(strip_root("temp/01ABC/x", "temp/01AB"), None);
        assert_eq!(strip_root("temp/01AB", "temp/01AB"), None);
    }
}
