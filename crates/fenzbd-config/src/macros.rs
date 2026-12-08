//! Declarative macros that turn one option list into a typed struct plus its
//! defaults, ini reading/writing, JSON view and generic keyed access.

/// Generate a struct from an option table.
///
/// ```text
/// option_struct! {
///     pub struct Foo {
///         extra { pub name: String }            // optional hand-managed fields
///         options {
///             /// docs
///             port: Int = 119, min(0), max(65535);
///         }
///     }
/// }
/// ```
///
/// Generated: the struct, `Default`, and `pub(crate)` helpers `read_options`,
/// `write_options`, `json_options`, `set_option`, `reset_option`,
/// `normalize_options`, `constraint`, `KEYS`.
macro_rules! option_struct {
    (
        $(#[$sm:meta])*
        $vis:vis struct $Ty:ident {
            $( extra { $( $(#[$em:meta])* $evis:vis $e:ident : $ety:ty ),* $(,)? } )?
            options {
                $(
                    $(#[$fm:meta])*
                    $f:ident : $K:ident = $def:expr $(, $cm:ident ( $($ca:expr),* ))* ;
                )*
            }
        }
    ) => {
        $(#[$sm])*
        #[derive(Clone, Debug, PartialEq)]
        $vis struct $Ty {
            $( $( $(#[$em])* $evis $e: $ety, )* )?
            $( $(#[$fm])* pub $f: <$crate::kind::$K as $crate::kind::Kind>::T, )*
        }

        impl Default for $Ty {
            fn default() -> Self {
                Self {
                    $( $( $e: Default::default(), )* )?
                    $( $f: <$crate::kind::$K as $crate::kind::Kind>::make($def), )*
                }
            }
        }

        #[allow(dead_code)]
        impl $Ty {
            /// Option keywords in table (= file) order.
            pub(crate) const KEYS: &'static [&'static str] = &[ $( stringify!($f), )* ];

            /// Constraints of an option, if the keyword exists.
            pub(crate) fn constraint(key: &str) -> Option<$crate::kind::Constraint> {
                $(
                    if key == stringify!($f) {
                        return Some($crate::kind::Constraint::NONE $(.$cm($($ca),*))*);
                    }
                )*
                let _ = key;
                None
            }

            /// Read all known options present in `sec` (invalid values keep the default).
            pub(crate) fn read_options(&mut self, sec: &$crate::ini::Section) {
                $(
                    if let Some(v) = sec.get(stringify!($f)) {
                        const C: $crate::kind::Constraint =
                            $crate::kind::Constraint::NONE $(.$cm($($ca),*))*;
                        if let Some(t) = <$crate::kind::$K as $crate::kind::Kind>::parse(v, &C) {
                            self.$f = t;
                        }
                    }
                )*
                let _ = sec;
            }

            /// Write options that differ from what `sec` already says.
            ///
            /// Missing keys are only added when `all` is set or the value is not
            /// the default; keys whose text already parses to the current value
            /// are left byte-for-byte untouched.
            pub(crate) fn write_options(
                &self,
                sec: &mut $crate::ini::Section,
                all: bool,
            ) -> $crate::error::Result<()> {
                $(
                    {
                        const C: $crate::kind::Constraint =
                            $crate::kind::Constraint::NONE $(.$cm($($ca),*))*;
                        let key = stringify!($f);
                        let default = <$crate::kind::$K as $crate::kind::Kind>::normalize(
                            &<$crate::kind::$K as $crate::kind::Kind>::make($def),
                            &C,
                        );
                        let changed = match sec.get(key) {
                            Some(ev) => {
                                <$crate::kind::$K as $crate::kind::Kind>::parse(ev, &C)
                                    .unwrap_or_else(|| default.clone())
                                    != self.$f
                            }
                            None => all || default != self.$f,
                        };
                        if changed {
                            sec.set(key, <$crate::kind::$K as $crate::kind::Kind>::render(&self.$f))?;
                        }
                    }
                )*
                let _ = (&sec, all);
                Ok(())
            }

            /// JSON view keyed by option name (`mask` hides passwords,
            /// `public_only` omits options hidden from the public API).
            pub(crate) fn json_options(
                &self,
                mask: bool,
                public_only: bool,
                out: &mut serde_json::Map<String, serde_json::Value>,
            ) {
                $(
                    {
                        const C: $crate::kind::Constraint =
                            $crate::kind::Constraint::NONE $(.$cm($($ca),*))*;
                        if !(public_only && !C.public) {
                            out.insert(
                                stringify!($f).to_owned(),
                                <$crate::kind::$K as $crate::kind::Kind>::json(&self.$f, mask),
                            );
                        }
                    }
                )*
                let _ = (mask, public_only, out);
            }

            /// Set one option from an ini/API value. `None` = unknown keyword.
            pub(crate) fn set_option(
                &mut self,
                key: &str,
                v: &$crate::ini::Value,
            ) -> Option<$crate::kind::SetOutcome> {
                $(
                    if key == stringify!($f) {
                        const C: $crate::kind::Constraint =
                            $crate::kind::Constraint::NONE $(.$cm($($ca),*))*;
                        type K = $crate::kind::$K;
                        if <K as $crate::kind::Kind>::ignores(v) {
                            return Some($crate::kind::SetOutcome::Ignored);
                        }
                        return Some(match <K as $crate::kind::Kind>::parse(v, &C) {
                            Some(t) => {
                                self.$f = t;
                                $crate::kind::SetOutcome::Applied
                            }
                            None if <K as $crate::kind::Kind>::RESET_ON_INVALID => {
                                self.$f = <K as $crate::kind::Kind>::make($def);
                                $crate::kind::SetOutcome::Applied
                            }
                            None => $crate::kind::SetOutcome::Invalid,
                        });
                    }
                )*
                let _ = (key, v);
                None
            }

            /// Reset one option to its default. Returns false for unknown keywords.
            pub(crate) fn reset_option(&mut self, key: &str) -> bool {
                $(
                    if key == stringify!($f) {
                        self.$f = <$crate::kind::$K as $crate::kind::Kind>::make($def);
                        return true;
                    }
                )*
                let _ = key;
                false
            }

            /// Re-apply clamps and validators to every option.
            pub(crate) fn normalize_options(&mut self) {
                $(
                    {
                        const C: $crate::kind::Constraint =
                            $crate::kind::Constraint::NONE $(.$cm($($ca),*))*;
                        self.$f = <$crate::kind::$K as $crate::kind::Kind>::normalize(&self.$f, &C);
                    }
                )*
            }
        }
    };
}

/// Generate the by-section-name dispatch over the flat option structs of `Config`.
macro_rules! flat_sections {
    ($( $f:ident : $Ty:ident ),* $(,)?) => {
        impl Config {
            /// Names of the flat (single-instance) sections in file order.
            pub const FLAT_SECTIONS: &'static [&'static str] = &[ $( stringify!($f), )* ];

            pub(crate) fn read_flat(&mut self, doc: &$crate::ini::Document) {
                $(
                    if let Some(sec) = doc.section(stringify!($f)) {
                        self.$f.read_options(sec);
                    }
                )*
            }

            pub(crate) fn write_flat(
                &self,
                doc: &mut $crate::ini::Document,
                all: bool,
            ) -> $crate::error::Result<()> {
                $(
                    {
                        let needs = all || doc.section(stringify!($f)).is_some() || {
                            let mut probe = $crate::ini::Document::new();
                            let sec = probe.ensure_section(stringify!($f))?;
                            self.$f.write_options(sec, false)?;
                            !sec.is_empty()
                        };
                        if needs {
                            let sec = doc.ensure_section(stringify!($f))?;
                            self.$f.write_options(sec, all)?;
                        }
                    }
                )*
                Ok(())
            }

            /// Option keywords of a flat section in file order (`None` for unknown sections).
            #[must_use]
            pub fn option_keys(section: &str) -> Option<&'static [&'static str]> {
                $( if section == stringify!($f) { return Some($Ty::KEYS); } )*
                None
            }

            pub(crate) fn flat_constraint(
                section: &str,
                key: &str,
            ) -> Option<$crate::kind::Constraint> {
                $( if section == stringify!($f) { return $Ty::constraint(key); } )*
                None
            }

            pub(crate) fn flat_json(
                &self,
                section: &str,
                mask: bool,
                public_only: bool,
            ) -> Option<serde_json::Map<String, serde_json::Value>> {
                $(
                    if section == stringify!($f) {
                        let mut m = serde_json::Map::new();
                        self.$f.json_options(mask, public_only, &mut m);
                        return Some(m);
                    }
                )*
                None
            }

            pub(crate) fn flat_set(
                &mut self,
                section: &str,
                key: &str,
                v: &$crate::ini::Value,
            ) -> Option<$crate::kind::SetOutcome> {
                $( if section == stringify!($f) { return self.$f.set_option(key, v); } )*
                None
            }

            pub(crate) fn flat_reset(&mut self, section: &str, key: &str) -> bool {
                $( if section == stringify!($f) { return self.$f.reset_option(key); } )*
                false
            }

            pub(crate) fn normalize_flat(&mut self) {
                $( self.$f.normalize_options(); )*
            }
        }
    };
}
