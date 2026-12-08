//! Value quoting, mirroring `ConfigObj._quote`.

use super::Value;
use crate::error::{Error, Result};

const WSPACE_PLUS: &[char] = &[' ', '\r', '\n', '\u{b}', '\t', '\'', '"'];

/// Render a value the way configobj writes it (without the `key = ` prefix).
///
/// Lists become `a, b, c`; one element `a,`; empty `,`. Strings are quoted only
/// when needed (commas, edge whitespace or quotes, `#`, newlines, empty).
///
/// # Errors
/// [`Error::Unquotable`] when no quoting style can represent the text.
pub fn quote_value(v: &Value) -> Result<String> {
    let text = quote_unchecked(v)?;
    // Never emit something that would not read back as the same value.
    let back = super::Document::parse(&format!("k = {text}\n"));
    match back {
        Ok(doc) if doc.root().get("k") == Some(v) => Ok(text),
        _ => Err(Error::Unquotable(v.to_joined())),
    }
}

fn quote_unchecked(v: &Value) -> Result<String> {
    match v {
        Value::Str(s) => quote_str(s, true),
        Value::List(l) => match l.as_slice() {
            [] => Ok(",".to_owned()),
            [one] => Ok(format!("{},", quote_str(one, false)?)),
            many => {
                let parts: Result<Vec<String>> = many.iter().map(|x| quote_str(x, false)).collect();
                Ok(parts?.join(", "))
            }
        },
    }
}

pub(super) fn quote_str(value: &str, multiline: bool) -> Result<String> {
    if value.is_empty() {
        return Ok("\"\"".to_owned());
    }
    let has_s = value.contains('\'');
    let has_d = value.contains('"');
    let has_nl = value.contains('\n');
    let has_hash = value.contains('#');
    let need_triple = multiline && ((has_s && has_d) || has_nl);

    let mut quoted: Option<String> = None; // None = unquoted
    if need_triple {
        quoted = Some(triple_quote(value)?);
    } else if has_nl {
        return Err(Error::Unquotable(value.to_owned()));
    } else {
        let first = value.chars().next().unwrap_or(' ');
        let last = value.chars().next_back().unwrap_or(' ');
        if WSPACE_PLUS.contains(&first) || WSPACE_PLUS.contains(&last) || value.contains(',') {
            quoted = Some(single_quote(value)?);
        }
    }
    if quoted.is_none() && has_hash {
        quoted = Some(single_quote(value)?);
    }
    Ok(quoted.unwrap_or_else(|| value.to_owned()))
}

fn single_quote(value: &str) -> Result<String> {
    let has_s = value.contains('\'');
    let has_d = value.contains('"');
    if has_s && has_d {
        Err(Error::Unquotable(value.to_owned()))
    } else if has_d {
        Ok(format!("'{value}'"))
    } else {
        Ok(format!("\"{value}\""))
    }
}

fn triple_quote(value: &str) -> Result<String> {
    let has_s3 = value.contains("'''");
    let has_d3 = value.contains("\"\"\"");
    if has_s3 && has_d3 {
        Err(Error::Unquotable(value.to_owned()))
    } else if has_d3 {
        Ok(format!("'''{value}'''"))
    } else {
        Ok(format!("\"\"\"{value}\"\"\""))
    }
}

/// Quote a key or section name: like a list element, and additionally whenever
/// it contains `=`, `#`, `[` or `]` (which would confuse the line grammar).
pub(super) fn quote_key(key: &str) -> Result<String> {
    if key.contains(['=', '#', '[', ']']) {
        single_quote(key)
    } else {
        quote_str(key, false)
    }
}
