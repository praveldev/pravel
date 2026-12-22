//! Joining, checking and comparing route paths written in NestJS syntax.

use crate::AppError;

/// Joins path parts with single slashes and a leading one, checks every segment and percent-encodes the
/// literal ones, because requests arrive encoded.
/// Fails with `InvalidRoute` when the result is malformed.
pub(crate) fn join_path(parts: &[&str]) -> Result<String, AppError> {
    let mut path = String::new();
    for segment in parts.iter().flat_map(|part| part.split('/')) {
        if !segment.is_empty() {
            path.push('/');
            path.push_str(segment);
        }
    }
    if path.is_empty() {
        path.push('/');
    }
    match check_path(&path).and_then(|()| encode_path(&path)) {
        Ok(encoded) => Ok(encoded),
        Err(reason) => Err(AppError::InvalidRoute { path, reason }),
    }
}

/// Checks parameter names, their uniqueness and the wildcard position. Fails with the reason.
fn check_path(path: &str) -> Result<(), String> {
    let mut names: Vec<&str> = Vec::new();
    let mut segments = path.split('/').skip(1).peekable();
    while let Some(segment) = segments.next() {
        let Some(name) = segment.strip_prefix([':', '*']) else {
            if segment.contains([':', '*', '{', '}', '?', '#']) {
                return Err(format!(
                    "`{segment}` contains a reserved character; a parameter takes a whole segment"
                ));
            }
            continue;
        };
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("`{segment}` is not a valid parameter name"));
        }
        if names.contains(&name) {
            return Err(format!("parameter `{name}` appears twice"));
        }
        names.push(name);
        if segment.starts_with('*') && segments.peek().is_some() {
            return Err(format!("`{segment}` must be the last segment"));
        }
    }
    Ok(())
}

/// Percent-encodes the path percent-encode set of the WHATWG URL standard, as browsers do, and writes existing
/// `%XX` in uppercase. `?`, `#`, `{` and `}` belong to the set too, but `check_path` has rejected them.
/// Fails with the reason at any other `%`.
fn encode_path(path: &str) -> Result<String, String> {
    let mut encoded = String::with_capacity(path.len());
    let mut rest = path.chars();
    while let Some(c) = rest.next() {
        if c == '%' {
            let digits = rest.as_str().get(..2).unwrap_or_default();
            if digits.len() != 2 || !digits.chars().all(|digit| digit.is_ascii_hexdigit()) {
                return Err("`%` must be followed by two hexadecimal digits".to_owned());
            }
            encoded.push('%');
            encoded.push_str(&digits.to_ascii_uppercase());
            rest.by_ref().take(2).for_each(drop);
        } else if !c.is_ascii()
            || c.is_ascii_control()
            || matches!(c, ' ' | '"' | '<' | '>' | '^' | '`')
        {
            for byte in c.encode_utf8(&mut [0; 4]).bytes() {
                encoded.push_str(&format!("%{byte:02X}"));
            }
        } else {
            encoded.push(c);
        }
    }
    Ok(encoded)
}

/// Returns the names of the parameters and of the wildcard.
pub(crate) fn path_params(path: &str) -> impl Iterator<Item = &str> {
    path.split('/')
        .filter_map(|segment| segment.strip_prefix([':', '*']))
}

/// Removes parameter names, so that paths matching the same requests compare equal.
pub(crate) fn path_shape(path: &str) -> String {
    let segments = path.split('/').map(|segment| match segment.chars().next() {
        Some(':') => ":",
        Some('*') => "*",
        _ => segment,
    });
    segments.collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Slash variants of the same parts give the same path.
    #[test]
    fn joins_with_single_slashes() {
        for parts in [
            ["api", "cats", ":id"],
            ["/api/", "/cats/", "/:id/"],
            ["", "api//cats", ":id"],
        ] {
            assert_eq!(join_path(&parts).unwrap(), "/api/cats/:id");
        }
        assert_eq!(join_path(&["", "/", ""]).unwrap(), "/");
        assert_eq!(join_path(&["files", "*rest"]).unwrap(), "/files/*rest");
    }

    /// Malformed paths are rejected with the full path.
    #[test]
    fn rejects_malformed_paths() {
        for path in [
            ":", "*", "a:b", "*rest/x", ":a/:a", "{id}", "a*", ":a-b", "a?b",
        ] {
            let error = join_path(&["x", path]).unwrap_err();
            assert!(
                matches!(&error, AppError::InvalidRoute { path: full, .. } if *full == format!("/x/{path}")),
                "{path}"
            );
        }
    }

    /// Literal segments are encoded once, whichever way they are written.
    #[test]
    fn encodes_literal_segments() {
        for (path, encoded) in [
            ("caf\u{e9}", "/caf%C3%A9"),
            ("caf%c3%a9", "/caf%C3%A9"),
            ("a b/\"<>^`\u{7f}", "/a%20b/%22%3C%3E%5E%60%7F"),
            ("a-b_c.d~!$&'()+,;=@[]|", "/a-b_c.d~!$&'()+,;=@[]|"),
            ("%41/:id", "/%41/:id"),
        ] {
            assert_eq!(join_path(&[path]).unwrap(), encoded);
        }
        for path in ["a%b", "a%", "a%4", "a%zz", "%\u{e9}", "%+1"] {
            let error = join_path(&[path]).unwrap_err();
            assert!(matches!(error, AppError::InvalidRoute { .. }), "{path}");
        }
    }

    /// Parameters and wildcards are listed in order.
    #[test]
    fn lists_parameters() {
        let names: Vec<_> = path_params("/a/:id/b/:name/*rest").collect();
        assert_eq!(names, ["id", "name", "rest"]);
    }

    /// Parameter names do not take part in comparisons, but their kind does.
    #[test]
    fn shape_ignores_names() {
        assert_eq!(path_shape("/a/:id/b"), path_shape("/a/:name/b"));
        assert_ne!(path_shape("/a/:id"), path_shape("/a/*id"));
        assert_ne!(path_shape("/a/:id"), path_shape("/a/id"));
    }
}
