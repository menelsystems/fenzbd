use super::*;

fn roundtrip(text: &str) {
    let doc = Document::parse(text).unwrap();
    assert_eq!(doc.render(), text, "not byte-identical");
}

fn val(text: &str) -> Value {
    parse_value(text).0
}

fn list(items: &[&str]) -> Value {
    Value::List(items.iter().map(|s| (*s).to_owned()).collect())
}

#[test]
fn values_scalar_and_quoted() {
    assert_eq!(val("abc"), Value::Str("abc".into()));
    assert_eq!(val(""), Value::Str(String::new()));
    assert_eq!(val("\"\""), Value::Str(String::new()));
    assert_eq!(val("''"), Value::Str(String::new()));
    assert_eq!(val("\"a, b\""), Value::Str("a, b".into()));
    assert_eq!(val("'say \"hi\"'"), Value::Str("say \"hi\"".into()));
    assert_eq!(val("  spaced   "), Value::Str("spaced".into()));
    assert_eq!(val("\" lead\""), Value::Str(" lead".into()));
}

#[test]
fn values_lists() {
    assert_eq!(val("a, b, c"), list(&["a", "b", "c"]));
    assert_eq!(val("a,"), list(&["a"]));
    assert_eq!(val(","), list(&[]));
    assert_eq!(val("*,"), list(&["*"]));
    assert_eq!(val("\"a b\", 'c,d', e"), list(&["a b", "c,d", "e"]));
    assert_eq!(val("a,,b"), list(&["a", "", "b"])); // lenient
    assert_eq!(val("a, \"\""), list(&["a", ""]));
    assert_eq!(val("x ,y"), list(&["x", "y"]));
}

#[test]
fn values_comments() {
    assert_eq!(
        parse_value("abc # note"),
        (Value::Str("abc".into()), Some("# note".into()))
    );
    assert_eq!(
        parse_value("\"a # b\" # note"),
        (Value::Str("a # b".into()), Some("# note".into()))
    );
    assert_eq!(
        parse_value("a, b # c"),
        (list(&["a", "b"]), Some("# c".into()))
    );
    assert_eq!(parse_value(", # c"), (list(&[]), Some("# c".into())));
    assert_eq!(
        parse_value("# only comment"),
        (Value::Str(String::new()), Some("# only comment".into()))
    );
}

#[test]
fn malformed_quotes_degrade() {
    assert_eq!(val("'abc"), Value::Str("'abc".into()));
    assert_eq!(val("\"abc\" def"), Value::Str("\"abc\" def".into()));
}

#[test]
fn quoting_rules() {
    let q = |s: &str| quote_value(&Value::Str(s.into())).unwrap();
    assert_eq!(q(""), "\"\"");
    assert_eq!(q("plain"), "plain");
    assert_eq!(q("a,b"), "\"a,b\"");
    assert_eq!(q(" lead"), "\" lead\"");
    assert_eq!(q("trail "), "\"trail \"");
    assert_eq!(q("a#b"), "\"a#b\"");
    assert_eq!(q("say \"x\""), "'say \"x\"'");
    assert_eq!(q("it's"), "it's");
    assert_eq!(q("it's, ok"), "\"it's, ok\"");
    assert_eq!(q("a'b\"c"), "\"\"\"a'b\"c\"\"\"");
    assert_eq!(q("line1\nline2"), "\"\"\"line1\nline2\"\"\"");
    let l = |v: &[&str]| quote_value(&list(v)).unwrap();
    assert_eq!(l(&[]), ",");
    assert_eq!(l(&["a"]), "a,");
    assert_eq!(l(&["a", "b c", "d,e", ""]), "a, b c, \"d,e\", \"\"");
    // not representable
    let both = "a'b\"c\"\"\"d'''e";
    assert!(quote_value(&Value::Str(both.into())).is_err());
    assert!(quote_value(&Value::List(vec!["x\ny".into(), "z".into()])).is_err());
}

#[test]
fn quote_then_parse_roundtrips() {
    for s in [
        "",
        "a",
        "a,b",
        " x ",
        "#",
        "a # b",
        "q\"q",
        "q'q",
        "mixed'\"",
        "multi\nline",
        "tab\t",
        "\"",
        "'",
        "''",
        "- -",
        "a=b",
    ] {
        let v = Value::Str(s.to_owned());
        let text = quote_value(&v).unwrap();
        // Multi-line values need the document parser (they span lines).
        let doc = Document::parse(&format!("k = {text}\n")).unwrap();
        assert_eq!(doc.root().get("k"), Some(&v), "{s:?} via {text:?}");
    }
    for l in [
        vec![],
        vec!["a".to_owned()],
        vec!["a".into(), "b".into()],
        vec!["a b".into(), "c,d".into(), "".into()],
        vec!["\"q\"".into()],
    ] {
        let v = Value::List(l);
        let text = quote_value(&v).unwrap();
        assert_eq!(parse_value(&text).0, v, "{text:?}");
    }
}

#[test]
fn document_structure() {
    let text = "__version__ = 19\n__encoding__ = utf-8\n[misc]\nport = 8080\n[servers]\n[[news.example.com]]\nname = news.example.com\nhost = news.example.com\n[[other]]\nhost = x\n[logging]\nlog_level = 1\n";
    let doc = Document::parse(text).unwrap();
    assert_eq!(
        doc.root().get("__version__"),
        Some(&Value::Str("19".into()))
    );
    let servers = doc.section("servers").unwrap();
    assert_eq!(servers.sections().count(), 2);
    assert_eq!(
        servers.section("other").unwrap().get("host"),
        Some(&Value::Str("x".into()))
    );
    assert_eq!(doc.section("logging").unwrap().depth(), 1);
    assert_eq!(servers.section("other").unwrap().depth(), 2);
    assert_eq!(doc.render(), text);
}

#[test]
fn roundtrip_preserves_everything() {
    roundtrip("");
    roundtrip("# just a comment\n");
    roundtrip("__version__ = 19\n");
    roundtrip("a = 1");
    roundtrip(
        "# head\n\n[misc]   # trailing\n  key   =   value   # c\n\n\n# before\nk2=v2\n[[sub]]\n    deep = 1\n# end comment\n",
    );
    roundtrip("k = \"\"\"multi\nline # not comment\nend\"\"\" # real\nz = 1\n");
    roundtrip("\u{feff}a = 1\n");
    roundtrip("a = 1\r\n[s]\r\nb = 2\r\n");
    roundtrip("[ spaced ]\nk = v\n[[ \"quoted name\" ]]\nk = v\n");
    roundtrip("\"quoted key\" = 5\n");
    roundtrip("odd = a,,b\nq = 'abc\n");
    roundtrip("[a]\n[[b]]\n[[[c]]]\nk = v\n[[d]]\n[e]\n");
    roundtrip("k = v\n\n\n");
    roundtrip("k = é ü 日本\n");
}

#[test]
fn syntax_errors() {
    assert!(Document::parse("not a keyword line\n").is_err());
    assert!(Document::parse("[a]\n[a]\n").is_err());
    assert!(Document::parse("[a]\n[[[b]]]\n").is_err());
    assert!(Document::parse("[[a]]\n").is_err());
    assert!(Document::parse("[a]]\n").is_err());
    assert!(Document::parse("k = \"\"\"never closed\n").is_err());
    assert!(Document::parse_bytes(&[0xff, 0xfe]).is_err());
    let e = Document::parse("ok = 1\nbad line\n").unwrap_err();
    assert!(matches!(e, Error::Syntax { line: 2, .. }));
}

#[test]
fn edit_touches_only_changed_line() {
    let text = "# top\n[misc]\n# about port\nport = 8080   # web port\nhost = 127.0.0.1\n\n[logging]\nlog_level = 1\n";
    let mut doc = Document::parse(text).unwrap();
    let misc = doc.section_mut("misc").unwrap();
    misc.set("port", Value::Str("9090".into())).unwrap();
    assert_eq!(
        doc.render(),
        "# top\n[misc]\n# about port\nport = 9090 # web port\nhost = 127.0.0.1\n\n[logging]\nlog_level = 1\n"
    );
    // setting an equal value keeps the original text, even with odd spacing
    let mut doc = Document::parse("[m]\nk   =   v\n").unwrap();
    doc.section_mut("m").unwrap().set("k", "v".into()).unwrap();
    assert_eq!(doc.render(), "[m]\nk   =   v\n");
}

#[test]
fn add_key_goes_after_last_scalar_before_subsections() {
    let text = "[s]\na = 1\n[[sub]]\nx = 1\n";
    let mut doc = Document::parse(text).unwrap();
    doc.section_mut("s").unwrap().set("b", "2".into()).unwrap();
    assert_eq!(doc.render(), "[s]\na = 1\nb = 2\n[[sub]]\nx = 1\n");
}

#[test]
fn add_new_file_layout() {
    let mut doc = Document::new();
    doc.root_mut().set("__version__", "19".into()).unwrap();
    let s = doc.ensure_section("servers").unwrap();
    let sub = s.ensure_section("news").unwrap();
    sub.set("host", "h".into()).unwrap();
    sub.set("list", list(&["a", "b"])).unwrap();
    assert_eq!(
        doc.render(),
        "__version__ = 19\n[servers]\n[[news]]\nhost = h\nlist = a, b\n"
    );
}

#[test]
fn new_entries_copy_indentation() {
    let mut doc = Document::parse("[a]\n    k = 1\n").unwrap();
    doc.section_mut("a").unwrap().set("n", "2".into()).unwrap();
    assert_eq!(doc.render(), "[a]\n    k = 1\n    n = 2\n");
}

#[test]
fn remove_key_and_section() {
    let mut doc = Document::parse("[a]\nk = 1\n[[b]]\nx = 1\n[[c]]\ny = 2\n").unwrap();
    let a = doc.section_mut("a").unwrap();
    assert_eq!(a.remove("k"), Some(Value::Str("1".into())));
    assert!(a.remove_section("b"));
    assert!(!a.remove_section("zz"));
    assert_eq!(doc.render(), "[a]\n[[c]]\ny = 2\n");
}

#[test]
fn inline_comment_kept_on_list_edit() {
    let mut doc = Document::parse("k = a, b # keep\n").unwrap();
    doc.root_mut().set("k", list(&["x"])).unwrap();
    assert_eq!(doc.render(), "k = x, # keep\n");
}

#[test]
fn multiline_value_edit() {
    let mut doc = Document::parse("k = \"\"\"a\nb\"\"\"\nz = 1\n").unwrap();
    assert_eq!(doc.root().get("k"), Some(&Value::Str("a\nb".into())));
    doc.root_mut().set("k", "short".into()).unwrap();
    assert_eq!(doc.render(), "k = short\nz = 1\n");
}

#[test]
fn crlf_new_lines_use_crlf() {
    let mut doc = Document::parse("a = 1\r\n").unwrap();
    doc.root_mut().set("b", "2".into()).unwrap();
    assert_eq!(doc.render(), "a = 1\r\nb = 2\r\n");
}

#[test]
fn duplicate_keys_keep_both_lines_last_wins() {
    let text = "[a]\nk = 1\nk = 2\n";
    let mut doc = Document::parse(text).unwrap();
    assert_eq!(doc.render(), text);
    assert_eq!(
        doc.section("a").unwrap().get("k"),
        Some(&Value::Str("2".into()))
    );
    doc.section_mut("a").unwrap().set("k", "3".into()).unwrap();
    assert_eq!(doc.render(), "[a]\nk = 1\nk = 3\n");
    doc.section_mut("a").unwrap().remove("k");
    assert_eq!(doc.render(), "[a]\n");
}

#[test]
fn mixed_line_endings_roundtrip_exactly() {
    for text in [
        "a = 1\r\nb = 2\n[s]\r\nc = 3\n\r\n# x\r\n",
        "a = 1\nb = 2\r\n",
        "a = 1\r\nb = 2",
        "\r\n\n\r\n",
    ] {
        roundtrip(text);
    }
    // editing a CRLF line keeps its CR; an LF line stays LF
    let mut doc = Document::parse("a = 1\r\nb = 2\n").unwrap();
    doc.root_mut().set("a", "9".into()).unwrap();
    doc.root_mut().set("b", "8".into()).unwrap();
    assert_eq!(doc.render(), "a = 9\r\nb = 8\n");
}

#[test]
fn keys_with_special_characters_are_quoted() {
    let mut doc = Document::new();
    for k in ["a=b", "a#b", "[x]", "has space", "q\"uote", "plain"] {
        doc.root_mut().set(k, "v".into()).unwrap();
    }
    let text = doc.render();
    let back = Document::parse(&text).unwrap();
    for k in ["a=b", "a#b", "[x]", "has space", "q\"uote", "plain"] {
        assert_eq!(
            back.root().get(k),
            Some(&Value::Str("v".into())),
            "{k}\n{text}"
        );
    }
    assert!(text.contains("\"a=b\" = v"));
    // section names too
    let mut doc = Document::new();
    doc.ensure_section("we]ird=#name")
        .unwrap()
        .set("k", "1".into())
        .unwrap();
    let back = Document::parse(&doc.render()).unwrap();
    assert!(back.section("we]ird=#name").is_some());
}

#[test]
fn quoting_never_corrupts_values() {
    // Exhaustive over short strings of troublesome characters: whatever we write
    // must read back identically, or be refused.
    let alphabet = ['a', ' ', ',', '#', '"', '\'', '=', '\n'];
    let mut count = 0;
    let mut stack: Vec<String> = vec![String::new()];
    while let Some(s) = stack.pop() {
        for v in [
            Value::Str(s.clone()),
            Value::List(vec![s.clone(), "x".into()]),
            Value::List(vec![s.clone()]),
        ] {
            if let Ok(text) = quote_value(&v) {
                let doc = Document::parse(&format!("k = {text}\n")).unwrap();
                assert_eq!(doc.root().get("k"), Some(&v), "{v:?} via {text:?}");
                count += 1;
            }
        }
        if s.chars().count() < 4 {
            for c in alphabet {
                let mut n = s.clone();
                n.push(c);
                stack.push(n);
            }
        }
    }
    assert!(count > 3000, "{count}");
}
