//! A small renderer for sabnzbd's Cheetah email templates.
//!
//! Supports exactly the subset the shipped templates (and the documented custom-template
//! examples) use, with Cheetah's whitespace rules:
//!
//! * `## comment` lines are dropped;
//! * `$name` and `${name}` substitute a variable; `$name[$key]` indexes a map;
//! * `<!--# if EXPR #-->` ... `<!--# else #-->` ... `<!--# end if #-->`;
//! * inline `<!--# if COND then A else B #-->` which prints `A` or `B`;
//! * `<!--# for $x in $list #-->` ... `<!--# end for #-->` over lists and over map keys;
//! * `<!--# slurp #-->` removes the following line break;
//! * expressions: string literals, variables, `==`, `!=`, `+`; a block `if` tests truthiness
//!   (non-empty string, `true`, non-zero number, non-empty list).
//!
//! A directive alone on its line is removed together with the line (Cheetah's "gobble").

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// A template variable.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// Text.
    Str(String),
    /// Flag.
    Bool(bool),
    /// Number.
    Int(i64),
    /// List of lines.
    List(Vec<String>),
    /// Ordered map from a name to a list of lines (the end-of-job `stages`).
    Map(Vec<(String, Vec<String>)>),
}

impl Value {
    fn truthy(&self) -> bool {
        match self {
            Value::Str(s) => !s.is_empty(),
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::List(l) => !l.is_empty(),
            Value::Map(m) => !m.is_empty(),
        }
    }

    fn text(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
            Value::Int(i) => i.to_string(),
            Value::List(l) => l.join(", "),
            Value::Map(m) => m
                .iter()
                .map(|(k, _)| k.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_owned())
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}
impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Value::Bool(b)
    }
}
impl From<i64> for Value {
    fn from(i: i64) -> Self {
        Value::Int(i)
    }
}

/// Variables available to a template.
pub type Vars = BTreeMap<String, Value>;

#[derive(Debug)]
enum Tok {
    Text(String),
    Dir(String),
}

#[derive(Debug)]
enum Node {
    Text(String),
    Inline(String),
    If(String, Vec<Node>, Vec<Node>),
    For(String, String, Vec<Node>),
}

fn tokenize(src: &str) -> Vec<Tok> {
    // Drop `##` comment lines first.
    let src: String = src
        .split_inclusive('\n')
        .filter(|l| !l.trim_start().starts_with("##"))
        .collect();
    let mut toks = Vec::new();
    let mut rest = src.as_str();
    let mut text = String::new();
    while let Some(start) = rest.find("<!--#") {
        let after = &rest[start + 5..];
        let Some(end) = after.find("#-->") else {
            break;
        };
        text.push_str(&rest[..start]);
        let body = after[..end].trim().to_owned();
        let mut tail = &after[end + 4..];

        // Standalone directive: only blanks before it on its line and after it up to the break.
        let line_start = text.rfind('\n').map_or(0, |i| i + 1);
        let before_blank = text[line_start..].chars().all(|c| c == ' ' || c == '\t');
        let eol = tail.find('\n');
        let after_blank = eol
            .map_or(tail, |i| &tail[..i])
            .chars()
            .all(|c| c == ' ' || c == '\t' || c == '\r');
        let is_slurp = body == "slurp";
        let inline_expr = body.starts_with("if ") && find_then(&body).is_some();
        if (is_slurp && after_blank) || (!is_slurp && !inline_expr && before_blank && after_blank) {
            if !is_slurp {
                text.truncate(line_start);
            }
            tail = eol.map_or("", |i| &tail[i + 1..]);
        }
        if !text.is_empty() {
            toks.push(Tok::Text(std::mem::take(&mut text)));
        }
        if !is_slurp {
            toks.push(Tok::Dir(body));
        }
        rest = tail;
    }
    text.push_str(rest);
    if !text.is_empty() {
        toks.push(Tok::Text(text));
    }
    toks
}

/// Position of a top-level ` then ` outside string literals.
fn find_then(body: &str) -> Option<usize> {
    let mut in_str = false;
    let b = body.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => in_str = !in_str,
            b'\\' if in_str => i += 1,
            b' ' if !in_str && body[i..].starts_with(" then ") => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse(
    toks: &mut std::iter::Peekable<std::vec::IntoIter<Tok>>,
    until: &[&str],
) -> (Vec<Node>, Option<String>) {
    let mut nodes = Vec::new();
    while let Some(t) = toks.next() {
        match t {
            Tok::Text(s) => nodes.push(Node::Text(s)),
            Tok::Dir(d) => {
                if until.contains(&d.as_str()) {
                    return (nodes, Some(d));
                }
                if let Some(cond) = d.strip_prefix("if ") {
                    if find_then(&d).is_some() {
                        nodes.push(Node::Inline(cond.to_owned()));
                    } else {
                        let (then, stop) = parse(toks, &["else", "end if"]);
                        let els = if stop.as_deref() == Some("else") {
                            parse(toks, &["end if"]).0
                        } else {
                            Vec::new()
                        };
                        nodes.push(Node::If(cond.to_owned(), then, els));
                    }
                } else if let Some(spec) = d.strip_prefix("for ") {
                    let (var, list) = spec
                        .split_once(" in ")
                        .map_or((spec, ""), |(a, b)| (a.trim(), b.trim()));
                    let (body, _) = parse(toks, &["end for"]);
                    nodes.push(Node::For(
                        var.trim_start_matches('$').to_owned(),
                        list.to_owned(),
                        body,
                    ));
                }
                // unknown directives are ignored
            }
        }
    }
    (nodes, None)
}

// ---- expressions -----------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum ExprTok {
    Str(String),
    Var(String),
    Eq,
    Ne,
    Plus,
    LBracket,
    RBracket,
    Then,
    Else,
}

fn lex(src: &str) -> Vec<ExprTok> {
    let c: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            ' ' | '\t' => i += 1,
            '"' | '\'' => {
                let q = c[i];
                let mut s = String::new();
                i += 1;
                while i < c.len() && c[i] != q {
                    if c[i] == '\\' && i + 1 < c.len() {
                        i += 1;
                    }
                    s.push(c[i]);
                    i += 1;
                }
                i += 1;
                out.push(ExprTok::Str(s));
            }
            '$' => {
                i += 1;
                let mut name = String::new();
                while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                    name.push(c[i]);
                    i += 1;
                }
                out.push(ExprTok::Var(name));
            }
            '=' if c.get(i + 1) == Some(&'=') => {
                out.push(ExprTok::Eq);
                i += 2;
            }
            '!' if c.get(i + 1) == Some(&'=') => {
                out.push(ExprTok::Ne);
                i += 2;
            }
            '+' => {
                out.push(ExprTok::Plus);
                i += 1;
            }
            '[' => {
                out.push(ExprTok::LBracket);
                i += 1;
            }
            ']' => {
                out.push(ExprTok::RBracket);
                i += 1;
            }
            ch if ch.is_alphabetic() => {
                let mut w = String::new();
                while i < c.len() && c[i].is_alphanumeric() {
                    w.push(c[i]);
                    i += 1;
                }
                match w.as_str() {
                    "then" => out.push(ExprTok::Then),
                    "else" => out.push(ExprTok::Else),
                    "True" | "true" => out.push(ExprTok::Str("True".into())),
                    _ => {}
                }
            }
            _ => i += 1,
        }
    }
    out
}

struct Eval<'a> {
    vars: &'a Vars,
    locals: &'a Vars,
    toks: Vec<ExprTok>,
    pos: usize,
}

impl Eval<'_> {
    fn peek(&self) -> Option<&ExprTok> {
        self.toks.get(self.pos)
    }

    fn lookup(&self, name: &str) -> Value {
        self.locals
            .get(name)
            .or_else(|| self.vars.get(name))
            .cloned()
            .unwrap_or_else(|| Value::Str(String::new()))
    }

    fn atom(&mut self) -> Value {
        let Some(t) = self.toks.get(self.pos).cloned() else {
            return Value::Str(String::new());
        };
        self.pos += 1;
        match t {
            ExprTok::Str(s) => Value::Str(s),
            ExprTok::Var(name) => {
                let mut v = self.lookup(&name);
                while self.peek() == Some(&ExprTok::LBracket) {
                    self.pos += 1;
                    let key = self.sum();
                    if self.peek() == Some(&ExprTok::RBracket) {
                        self.pos += 1;
                    }
                    v = match (&v, key.text()) {
                        (Value::Map(m), k) => m
                            .iter()
                            .find(|(name, _)| *name == k)
                            .map_or(Value::List(Vec::new()), |(_, l)| Value::List(l.clone())),
                        (Value::List(l), k) => k
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| l.get(i))
                            .map_or(Value::Str(String::new()), |s| Value::Str(s.clone())),
                        _ => Value::Str(String::new()),
                    };
                }
                v
            }
            _ => Value::Str(String::new()),
        }
    }

    fn sum(&mut self) -> Value {
        let mut v = self.atom();
        while self.peek() == Some(&ExprTok::Plus) {
            self.pos += 1;
            let r = self.atom();
            v = Value::Str(v.text() + &r.text());
        }
        v
    }

    fn cond(&mut self) -> Value {
        let l = self.sum();
        match self.peek() {
            Some(ExprTok::Eq) => {
                self.pos += 1;
                let r = self.sum();
                Value::Bool(l.text() == r.text())
            }
            Some(ExprTok::Ne) => {
                self.pos += 1;
                let r = self.sum();
                Value::Bool(l.text() != r.text())
            }
            _ => l,
        }
    }

    /// `COND [then A else B]`
    fn full(&mut self) -> Value {
        let c = self.cond();
        if self.peek() == Some(&ExprTok::Then) {
            self.pos += 1;
            let a = self.sum();
            let b = if self.peek() == Some(&ExprTok::Else) {
                self.pos += 1;
                self.sum()
            } else {
                Value::Str(String::new())
            };
            return if c.truthy() { a } else { b };
        }
        c
    }
}

fn eval(expr: &str, vars: &Vars, locals: &Vars) -> Value {
    Eval {
        vars,
        locals,
        toks: lex(expr),
        pos: 0,
    }
    .full()
}

fn substitute(text: &str, vars: &Vars, locals: &Vars, out: &mut String) {
    let mut chars = text.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch != '$' {
            out.push(ch);
            continue;
        }
        let rest = &text[i + 1..];
        let (name, consumed) = if let Some(inner) = rest.strip_prefix('{') {
            match inner.find('}') {
                Some(e) => (&inner[..e], e + 2),
                None => ("", 0),
            }
        } else {
            let n = rest
                .char_indices()
                .take_while(|(j, c)| {
                    c.is_alphabetic() || *c == '_' || (*j > 0 && c.is_ascii_digit())
                })
                .last()
                .map_or(0, |(j, c)| j + c.len_utf8());
            (&rest[..n], n)
        };
        if name.is_empty() {
            out.push('$');
            continue;
        }
        let v = locals
            .get(name)
            .or_else(|| vars.get(name))
            .map_or_else(String::new, Value::text);
        out.push_str(&v);
        // skip the consumed name characters
        let target = i + 1 + consumed;
        while chars.peek().is_some_and(|(j, _)| *j < target) {
            chars.next();
        }
    }
}

fn render_nodes(nodes: &[Node], vars: &Vars, locals: &mut Vars, out: &mut String) {
    for n in nodes {
        match n {
            Node::Text(t) => substitute(t, vars, locals, out),
            Node::Inline(e) => {
                let _ = write!(out, "{}", eval(e, vars, locals).text());
            }
            Node::If(cond, then, els) => {
                let branch = if eval(cond, vars, locals).truthy() {
                    then
                } else {
                    els
                };
                render_nodes(branch, vars, locals, out);
            }
            Node::For(var, list, body) => {
                let items: Vec<Value> = match eval(list, vars, locals) {
                    Value::List(l) => l.into_iter().map(Value::Str).collect(),
                    Value::Map(m) => m.into_iter().map(|(k, _)| Value::Str(k)).collect(),
                    _ => Vec::new(),
                };
                let saved = locals.get(var).cloned();
                for item in items {
                    locals.insert(var.clone(), item);
                    render_nodes(body, vars, locals, out);
                }
                match saved {
                    Some(v) => {
                        locals.insert(var.clone(), v);
                    }
                    None => {
                        locals.remove(var);
                    }
                }
            }
        }
    }
}

/// Render `template` with `vars`.
pub fn render(template: &str, vars: &Vars) -> String {
    let mut toks = tokenize(template).into_iter().peekable();
    let (nodes, _) = parse(&mut toks, &[]);
    let mut out = String::new();
    render_nodes(&nodes, vars, &mut Vars::new(), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, Value)]) -> Vars {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    #[test]
    fn substitution_and_comments() {
        let v = vars(&[("name", "Foo".into()), ("n", 3.into())]);
        assert_eq!(
            render("## c\nHello $name!\nCost $5 ${n}x\n", &v),
            "Hello Foo!\nCost $5 3x\n"
        );
        assert_eq!(render("$missing|", &v), "|");
    }

    #[test]
    fn block_if_else_gobbles_directive_lines() {
        let t = "a\n<!--#if $ok #-->\nyes\n<!--#else#-->\nno\n<!--#end if#-->\nb\n";
        assert_eq!(render(t, &vars(&[("ok", true.into())])), "a\nyes\nb\n");
        assert_eq!(render(t, &vars(&[("ok", false.into())])), "a\nno\nb\n");
    }

    #[test]
    fn inline_conditionals() {
        let t = "job <!--#if $status then \"completed\" else \"failed\" #--> $name";
        let v = vars(&[("status", true.into()), ("name", "X".into())]);
        assert_eq!(render(t, &v), "job completed X");
        let t = "(<!--#if $msgid==\"\" then \"\" else \"(newzbin #\" + $msgid + \")\"#-->)";
        assert_eq!(render(t, &vars(&[("msgid", "".into())])), "()");
        assert_eq!(
            render(t, &vars(&[("msgid", "12".into())])),
            "((newzbin #12))"
        );
    }

    #[test]
    fn comparisons() {
        let v = vars(&[("script", "".into())]);
        let t = "<!--#if $script!=\"\" #-->\nS\n<!--#end if#-->\nend\n";
        assert_eq!(render(t, &v), "end\n");
        let v = vars(&[("script", "x.sh".into())]);
        assert_eq!(render(t, &v), "S\nend\n");
    }

    #[test]
    fn for_loops_with_slurp_and_map_index() {
        let stages = Value::Map(vec![
            ("Download".into(), vec!["ok".into(), "fast".into()]),
            ("Unpack".into(), vec!["done".into()]),
        ]);
        let t = "<!--#for $stage in $stages #-->\nStage $stage <!--#slurp#-->\n<!--#for $r in $stages[$stage]#-->\n  $r <!--#slurp#-->\n<!--#end for#-->\n<!--#end for#-->\nEND\n";
        let out = render(t, &vars(&[("stages", stages)]));
        assert_eq!(out, "Stage Download   ok   fast Stage Unpack   done END\n");
    }

    #[test]
    fn list_loop() {
        let t = "<!--#for $job in $jobs#-->\n    $job <!--#slurp#-->\n<!--#end for#-->\nBye\n";
        let v = vars(&[("jobs", Value::List(vec!["a".into(), "b".into()]))]);
        assert_eq!(render(t, &v), "    a     b Bye\n");
    }

    #[test]
    fn default_templates_render() {
        let t = include_str!("../../templates/badfetch-en.tmpl");
        let v = vars(&[
            ("to", "me@x".into()),
            ("from", "sab@x".into()),
            ("date", "Mon, 6 Jan 2025 10:00:00 +0000".into()),
            ("url", "http://u/x.nzb".into()),
            ("msg", "File not on server".into()),
        ]);
        let out = render(t, &v);
        assert!(out.starts_with("To: me@x\nFrom: sab@x\nDate: Mon, 6 Jan 2025 10:00:00 +0000\nSubject: [fenzbd] Could not fetch NZB\nX-priority: 5\nX-MS-priority: 5\n\nFetching"), "{out}");
        assert!(
            out.contains("failed:\n    http://u/x.nzb\n\nReason: File not on server\n"),
            "{out}"
        );
        assert!(out.ends_with("--\nfenzbd\n"));
    }
}
