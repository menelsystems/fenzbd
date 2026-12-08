//! NZB serialisation.

use std::fmt::Write;

use crate::model::Nzb;

fn valid_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}')
}

fn escape(out: &mut String, s: &str, attribute: bool) {
    for c in s.chars().filter(|c| valid_xml_char(*c)) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attribute => out.push_str("&quot;"),
            '\'' if attribute => out.push_str("&apos;"),
            '\n' | '\r' | '\t' if attribute => {
                let _ = write!(out, "&#{};", c as u32);
            }
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
}

fn meta(out: &mut String, kind: &str, value: &str) {
    out.push_str("    <meta type=\"");
    escape(out, kind, true);
    out.push_str("\">");
    escape(out, value, false);
    out.push_str("</meta>\n");
}

impl Nzb {
    /// Serialise as a standard NZB 1.1 document (UTF-8, newzbin namespace and DTD).
    ///
    /// Characters XML 1.0 cannot carry (control characters) are dropped, so
    /// `Nzb::parse(&nzb.to_xml())` reproduces the model for any model free of control characters.
    /// Meta values that are empty are not written (the parser would ignore them).
    pub fn to_xml(&self) -> String {
        let mut out = String::with_capacity(256 + self.segment_count() * 120);
        out.push_str(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE nzb PUBLIC \"-//newzBin//DTD NZB 1.1//EN\" \"http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd\">\n\
             <nzb xmlns=\"http://www.newzbin.com/DTD/2003/nzb\">\n",
        );
        let m = &self.meta;
        let has_meta = m.title.is_some()
            || !m.passwords.is_empty()
            || m.category.is_some()
            || !m.tags.is_empty()
            || !m.other.is_empty();
        if has_meta {
            out.push_str("  <head>\n");
            if let Some(t) = &m.title {
                meta(&mut out, "title", t);
            }
            for p in &m.passwords {
                meta(&mut out, "password", p);
            }
            if let Some(c) = &m.category {
                meta(&mut out, "category", c);
            }
            for t in &m.tags {
                meta(&mut out, "tag", t);
            }
            for (k, v) in &m.other {
                meta(&mut out, k, v);
            }
            out.push_str("  </head>\n");
        }
        for f in &self.files {
            out.push_str("  <file poster=\"");
            escape(&mut out, &f.poster, true);
            let _ = write!(out, "\" date=\"{}\" subject=\"", f.date);
            escape(&mut out, &f.subject, true);
            out.push_str("\">\n    <groups>\n");
            for g in &f.groups {
                out.push_str("      <group>");
                escape(&mut out, g, false);
                out.push_str("</group>\n");
            }
            out.push_str("    </groups>\n    <segments>\n");
            for s in &f.segments {
                let _ = write!(
                    out,
                    "      <segment bytes=\"{}\" number=\"{}\">",
                    s.bytes, s.number
                );
                escape(&mut out, s.message_id.as_str(), false);
                out.push_str("</segment>\n");
            }
            out.push_str("    </segments>\n  </file>\n");
        }
        out.push_str("</nzb>\n");
        out
    }
}
