#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Transform {
    Trim,
    Upper,
    Lower,
    SingleLine,
}

impl Transform {
    pub(super) const ALL: [Self; 4] = [Self::Trim, Self::Upper, Self::Lower, Self::SingleLine];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Trim => "Trim",
            Self::Upper => "Uppercase",
            Self::Lower => "Lowercase",
            Self::SingleLine => "Single line",
        }
    }

    pub(super) fn cycle(self, forward: bool) -> Self {
        let index = Self::ALL.iter().position(|&item| item == self).unwrap_or(0);
        let step = if forward { 1 } else { Self::ALL.len() - 1 };
        Self::ALL[(index + step) % Self::ALL.len()]
    }

    pub(super) fn apply(self, text: &str, limit: usize) -> Result<String, &'static str> {
        let result = match self {
            Self::Trim => text.trim().to_owned(),
            Self::Upper => text.to_uppercase(),
            Self::Lower => text.to_lowercase(),
            Self::SingleLine => {
                let mut line = String::new();
                for word in text.split_whitespace() {
                    if !line.is_empty() {
                        line.push(' ');
                    }
                    line.push_str(word);
                }
                line
            }
        };
        if result.is_empty() {
            Err("The result is empty")
        } else if result.len() > limit {
            Err("The result exceeds the clipboard limit")
        } else {
            Ok(result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Transform::*;

    #[test]
    fn trim_preserves_internal_whitespace_while_single_line_collapses_it() {
        let text = "\u{2003}one\r\n\t two\u{a0}";
        assert_eq!(Trim.apply(text, 32).unwrap(), "one\r\n\t two");
        assert_eq!(SingleLine.apply(text, 32).unwrap(), "one two");
        for mode in [Trim, SingleLine] {
            assert!(mode.apply(" \n\t", 8).is_err());
        }
    }

    #[test]
    fn unicode_case_conversion_checks_the_result_in_bytes() {
        assert_eq!(Upper.apply("Straße", 7).unwrap(), "STRASSE");
        assert_eq!(Lower.apply("İ", 3).unwrap(), "i\u{307}");
        assert!(Lower.apply("İ", 2).is_err());
        assert_eq!(Trim.cycle(false), SingleLine);
        assert_eq!(SingleLine.cycle(true), Trim);
    }
}
