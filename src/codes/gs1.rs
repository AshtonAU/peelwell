//! GS1 application identifiers in the human-readable form printed on the label.
//! Field formats follow the GS1 Barcode Syntax Dictionary.
use super::linear::gs1_check;

enum Field {
    Identifier(usize),
    Date,
    Measurement,
    Count,
    Text(usize),
}

impl Field {
    fn for_ai(ai: &str) -> Option<Self> {
        Some(match ai {
            "00" => Self::Identifier(18),
            "01" | "02" => Self::Identifier(14),
            "410" | "411" | "412" | "413" | "414" | "415" => Self::Identifier(13),
            "11" | "13" | "15" | "17" => Self::Date,
            "30" | "37" => Self::Count,
            "10" | "21" | "420" => Self::Text(20),
            "400" => Self::Text(30),
            "8020" => Self::Text(25),
            // The final digit places the decimal point. The gaps are unallocated.
            _ if ai.len() == 4
                && ai.as_bytes()[3] <= b'5'
                && matches!(ai[..3].parse::<u16>().ok()?, 310..=316 | 320..=337 | 340..=357 | 360..=369) =>
            {
                Self::Measurement
            }
            _ => return None,
        })
    }

    fn validate(&self, ai: &str, value: &str) -> Result<(), String> {
        let (min, max) = match *self {
            Self::Identifier(n) => (n, n),
            Self::Measurement | Self::Date => (6, 6),
            Self::Count => (1, 8),
            Self::Text(max) => (1, max),
        };
        let text = matches!(self, Self::Text(_));
        if !(min..=max).contains(&value.len())
            || !value.bytes().all(|b| {
                if text {
                    b.is_ascii_alphanumeric() || br#"!"%&'()*+,-./:;<=>?_"#.contains(&b)
                } else {
                    b.is_ascii_digit()
                }
            })
        {
            let length = if min == max {
                max.to_string()
            } else {
                format!("{min}–{max}")
            };
            let unit = if text { "GS1 characters" } else { "digits" };
            return Err(format!("({ai}) needs {length} {unit}."));
        }
        match self {
            Self::Identifier(_) => {
                let digits: Vec<_> = value.bytes().map(|d| d - b'0').collect();
                let (check, body) = digits.split_last().expect("validated length");
                let expected = gs1_check(body);
                if *check != expected {
                    return Err(format!(
                        "({ai}) has the wrong check digit. Expected {expected}."
                    ));
                }
            }
            Self::Date => {
                let pair =
                    |i: usize| (value.as_bytes()[i] - b'0') * 10 + value.as_bytes()[i + 1] - b'0';
                let last_day = match pair(2) {
                    1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
                    4 | 6 | 9 | 11 => 30,
                    2 => {
                        if pair(0).is_multiple_of(4) {
                            29
                        } else {
                            28
                        }
                    }
                    _ => return Err(format!("({ai}) needs a valid month in YYMMDD.")),
                };
                // GS1 permits day 00 for an unspecified day of the month.
                if pair(4) > last_day {
                    return Err(format!("({ai}) needs a valid day in YYMMDD."));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn identifier(input: &str) -> Option<(&str, &str)> {
    let rest = input.strip_prefix('(')?;
    let n = rest.bytes().take(5).take_while(u8::is_ascii_digit).count();
    if !(2..=4).contains(&n) {
        return None;
    }
    Some((&rest[..n], rest[n..].strip_prefix(')')?))
}

/// Parsed element strings borrow both scanner data and the parenthesised caption
/// from the design. Separators are derived from the AI's predefined length.
pub(super) struct Elements<'a> {
    pub encoded: String,
    captions: Vec<&'a str>,
}

impl Elements<'_> {
    /// Break between whole identifiers when several fields need a narrow label.
    pub fn caption_lines(&self, width: u32) -> Vec<String> {
        // Six dots per character leaves room for a twelve-dot condensed caption.
        let columns = (width / 6) as usize;
        let mut lines = Vec::<String>::new();
        for value in &self.captions {
            if let Some(line) = lines.last_mut()
                && line.len() + 1 + value.len() <= columns
            {
                line.push(' ');
                line.push_str(value);
            } else {
                lines.push((*value).to_owned());
            }
        }
        lines
    }
}

/// Encoded element string without the symbology's leading FNC1. Variable-length
/// fields followed by another AI end with the scanner's group separator.
pub(super) fn parse(input: &str) -> Result<Elements<'_>, String> {
    if input.is_empty() || !input.starts_with('(') {
        return Err("Enter identifiers in parentheses, for example (10)ABC123.".into());
    }
    let mut rest = input;
    let mut encoded = String::new();
    let mut captions = Vec::new();
    while !rest.is_empty() {
        let (ai, data) = identifier(rest)
            .ok_or("Enter each GS1 identifier in parentheses, for example (17)261231.")?;
        let field =
            Field::for_ai(ai).ok_or_else(|| format!("Unsupported GS1 identifier ({ai})."))?;
        // A parenthesised number introduces the next AI. Other parentheses may
        // occur in GS1 text, such as a batch named LOT(A).
        let next = data
            .match_indices('(')
            .find(|(offset, _)| identifier(&data[*offset..]).is_some())
            .map_or(data.len(), |(offset, _)| offset);
        let (value, remaining) = data.split_at(next);
        field.validate(ai, value)?;
        captions.push(&rest[..rest.len() - remaining.len()]);
        encoded.push_str(ai);
        encoded.push_str(value);
        if !remaining.is_empty() && matches!(field, Field::Text(_) | Field::Count) {
            encoded.push('\x1d');
        }
        rest = remaining;
    }
    Ok(Elements { encoded, captions })
}

#[cfg(test)]
mod tests {
    fn elements(input: &str) -> Result<String, String> {
        super::parse(input).map(|data| data.encoded)
    }
    #[test]
    fn identifiers_measurements_and_separators() {
        assert_eq!(
            elements("(01)09501101530003(17)261231(10)ABC123").unwrap(),
            "01095011015300031726123110ABC123"
        );
        assert_eq!(
            elements("(10)LOT(A)(3102)001230(30)7(37)21").unwrap(),
            "10LOT(A)\x1d3102001230307\x1d3721"
        );
        for input in [
            "(00)000000000000000000",
            "(02)09501101530003",
            "(11)240229",
            "(13)260100",
            "(15)261230",
            "(21)2",
            "(3695)111111",
            "(400)PO/31",
            "(410)0000000000000",
            "(415)0000000000000",
            "(420)12345",
            "(8020)A1",
        ] {
            assert!(elements(input).is_ok(), "{input}");
        }
        for input in [
            "",
            "10LOTA",
            "(01)09501101530004",
            "(01)12",
            "(30)one",
            "(17)260229",
            "(17)260431",
            "(17)260000",
            "(3170)123456",
            "(3696)123456",
            "(3701)000000",
            "(37)123456789",
            "(10)",
            "(10)bad#",
            "(400)hello world",
            "(00)000000000000000001",
            "(10)A(99)B",
        ] {
            assert!(elements(input).is_err(), "{input}");
        }
    }
}
