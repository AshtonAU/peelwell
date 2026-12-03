//! QR error correction and the content helpers that build a QR payload from named fields.
use serde::{Deserialize, Serialize};

/// The least error correction a QR code carries. The encoder raises it when that costs no
/// extra size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QrEcc {
    /// About 7% of the code can be lost.
    Low,
    /// About 15%: Peelwell's default, and every code from before the setting existed.
    #[default]
    Medium,
    /// About 25%.
    Quartile,
    /// About 30%.
    High,
}

impl QrEcc {
    pub const ALL: [QrEcc; 4] = [QrEcc::Low, QrEcc::Medium, QrEcc::Quartile, QrEcc::High];

    pub fn is_medium(&self) -> bool {
        *self == QrEcc::Medium
    }

    /// The letter QR uses for the level.
    pub fn letter(self) -> &'static str {
        match self {
            QrEcc::Low => "L",
            QrEcc::Medium => "M",
            QrEcc::Quartile => "Q",
            QrEcc::High => "H",
        }
    }

    /// Accepts a level's letter or name, in any case.
    pub fn parse(text: &str) -> Option<QrEcc> {
        match text.trim().to_ascii_lowercase().as_str() {
            "l" | "low" => Some(QrEcc::Low),
            "m" | "medium" => Some(QrEcc::Medium),
            "q" | "quartile" => Some(QrEcc::Quartile),
            "h" | "high" => Some(QrEcc::High),
            _ => None,
        }
    }

    pub(crate) fn level(self) -> qrcodegen::QrCodeEcc {
        match self {
            QrEcc::Low => qrcodegen::QrCodeEcc::Low,
            QrEcc::Medium => qrcodegen::QrCodeEcc::Medium,
            QrEcc::Quartile => qrcodegen::QrCodeEcc::Quartile,
            QrEcc::High => qrcodegen::QrCodeEcc::High,
        }
    }
}

/// How a Wi-Fi network is secured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WifiSecurity {
    /// WPA, WPA2 or WPA3 personal.
    #[default]
    Wpa,
    Wep,
    /// An open network.
    None,
}

impl WifiSecurity {
    pub const ALL: [WifiSecurity; 3] = [WifiSecurity::Wpa, WifiSecurity::Wep, WifiSecurity::None];

    pub fn title(self) -> &'static str {
        match self {
            WifiSecurity::Wpa => "WPA",
            WifiSecurity::Wep => "WEP",
            WifiSecurity::None => "Open",
        }
    }

    pub fn parse(text: &str) -> Option<WifiSecurity> {
        match text.trim().to_ascii_lowercase().as_str() {
            "wpa" | "wpa2" | "wpa3" | "wpa/wpa2" | "wpa/wpa2/wpa3" => Some(WifiSecurity::Wpa),
            "wep" => Some(WifiSecurity::Wep),
            "none" | "open" | "nopass" => Some(WifiSecurity::None),
            _ => None,
        }
    }
}

/// The fields a QR content helper keeps so the code can be edited again. Every text field may
/// hold `{name}` and `{detail}`; they are filled in before the payload is built, so each
/// variant's values are escaped correctly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QrContent {
    Url {
        url: String,
    },
    Text {
        text: String,
    },
    Wifi {
        ssid: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        password: String,
        #[serde(default)]
        security: WifiSecurity,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        hidden: bool,
    },
    Contact {
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        phone: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        email: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        organisation: String,
    },
    Geo {
        latitude: String,
        longitude: String,
    },
    Mecard {
        name: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        phone: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        email: String,
    },
    Phone {
        number: String,
    },
    Sms {
        number: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        message: String,
    },
    Email {
        address: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        subject: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        body: String,
    },
}

/// The helper kinds, in the order the editor offers them.
pub const QR_HELPERS: [&str; 9] = [
    "url", "text", "wifi", "contact", "phone", "sms", "email", "geo", "mecard",
];

impl QrContent {
    /// A blank helper of the named kind.
    pub fn blank(kind: &str) -> Option<QrContent> {
        Some(match kind {
            "url" => QrContent::Url { url: String::new() },
            "text" => QrContent::Text {
                text: String::new(),
            },
            "wifi" => QrContent::Wifi {
                ssid: String::new(),
                password: String::new(),
                security: WifiSecurity::Wpa,
                hidden: false,
            },
            "contact" => QrContent::Contact {
                name: String::new(),
                phone: String::new(),
                email: String::new(),
                organisation: String::new(),
            },
            "geo" => QrContent::Geo {
                latitude: String::new(),
                longitude: String::new(),
            },
            "mecard" => QrContent::Mecard {
                name: String::new(),
                phone: String::new(),
                email: String::new(),
            },
            "phone" => QrContent::Phone {
                number: String::new(),
            },
            "sms" => QrContent::Sms {
                number: String::new(),
                message: String::new(),
            },
            "email" => QrContent::Email {
                address: String::new(),
                subject: String::new(),
                body: String::new(),
            },
            _ => return None,
        })
    }

    pub fn kind(&self) -> &'static str {
        match self {
            QrContent::Url { .. } => "url",
            QrContent::Text { .. } => "text",
            QrContent::Wifi { .. } => "wifi",
            QrContent::Contact { .. } => "contact",
            QrContent::Geo { .. } => "geo",
            QrContent::Mecard { .. } => "mecard",
            QrContent::Phone { .. } => "phone",
            QrContent::Sms { .. } => "sms",
            QrContent::Email { .. } => "email",
        }
    }

    pub fn title(kind: &str) -> &'static str {
        match kind {
            "url" => "Link",
            "text" => "Text",
            "wifi" => "Wi-Fi",
            "contact" => "Contact",
            "geo" => "Location",
            "mecard" => "MeCard",
            "phone" => "Phone",
            "sms" => "SMS",
            "email" => "Email",
            _ => "Custom",
        }
    }

    /// The text fields as `(key, title, value)`, in editing order.
    pub fn fields(&self) -> Vec<(&'static str, &'static str, &str)> {
        match self {
            QrContent::Url { url } => vec![("url", "Web address", url)],
            QrContent::Text { text } => vec![("text", "Text", text)],
            QrContent::Wifi { ssid, password, .. } => vec![
                ("ssid", "Network name", ssid),
                ("password", "Password", password),
            ],
            QrContent::Contact {
                name,
                phone,
                email,
                organisation,
            } => vec![
                ("name", "Name", name),
                ("phone", "Phone", phone),
                ("email", "Email", email),
                ("organisation", "Organisation", organisation),
            ],
            QrContent::Geo {
                latitude,
                longitude,
            } => vec![
                ("latitude", "Latitude", latitude),
                ("longitude", "Longitude", longitude),
            ],
            QrContent::Mecard { name, phone, email } => vec![
                ("name", "Name", name),
                ("phone", "Phone number", phone),
                ("email", "Email address", email),
            ],
            QrContent::Phone { number } => vec![("number", "Phone number", number)],
            QrContent::Sms { number, message } => vec![
                ("number", "Phone number", number),
                ("message", "Message", message),
            ],
            QrContent::Email {
                address,
                subject,
                body,
            } => vec![
                ("address", "Email address", address),
                ("subject", "Subject", subject),
                ("body", "Message", body),
            ],
        }
    }

    pub(crate) fn active_fields(&self) -> Vec<(&'static str, &'static str, &str)> {
        let mut fields = self.fields();
        if matches!(
            self,
            QrContent::Wifi {
                security: WifiSecurity::None,
                ..
            }
        ) {
            fields.retain(|(key, _, _)| *key != "password");
        }
        fields
    }

    /// Sets a text field by key. False when this helper has no such field.
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        let slot = match (self, key) {
            (QrContent::Geo { latitude, .. }, "latitude") => latitude,
            (QrContent::Geo { longitude, .. }, "longitude") => longitude,
            (QrContent::Url { url }, "url") => url,
            (QrContent::Text { text }, "text") => text,
            (QrContent::Wifi { ssid, .. }, "ssid") => ssid,
            (QrContent::Wifi { password, .. }, "password") => password,
            (QrContent::Contact { name, .. } | QrContent::Mecard { name, .. }, "name") => name,
            (QrContent::Contact { phone, .. } | QrContent::Mecard { phone, .. }, "phone") => phone,
            (QrContent::Contact { email, .. } | QrContent::Mecard { email, .. }, "email") => email,
            (QrContent::Contact { organisation, .. }, "organisation") => organisation,
            (QrContent::Phone { number }, "number") => number,
            (QrContent::Sms { number, .. }, "number") => number,
            (QrContent::Sms { message, .. }, "message") => message,
            (QrContent::Email { address, .. }, "address") => address,
            (QrContent::Email { subject, .. }, "subject") => subject,
            (QrContent::Email { body, .. }, "body") => body,
            _ => return false,
        };
        *slot = value.to_string();
        true
    }

    /// The same helper with `{name}` and `{detail}` filled in.
    pub fn resolved(&self, name: &str, detail: &str) -> QrContent {
        let mut out = self.clone();
        for (key, _, value) in self.fields() {
            out.set(
                key,
                &value.replace("{name}", name).replace("{detail}", detail),
            );
        }
        out
    }

    /// The text the QR code holds. Fails when a required field is empty or malformed.
    pub fn payload(&self) -> Result<String, String> {
        Ok(match self {
            QrContent::Url { url } => {
                let url = required(url, "web address")?;
                if url.contains(char::is_whitespace) {
                    return Err("A web address can't contain spaces.".into());
                }
                if url.contains("://") || url.starts_with("mailto:") {
                    url.to_string()
                } else {
                    format!("https://{url}")
                }
            }
            QrContent::Text { text } => required(text, "text")?.to_string(),
            QrContent::Wifi {
                ssid,
                password,
                security,
                hidden,
            } => {
                let ssid = required(ssid, "network name")?;
                let kind = match security {
                    WifiSecurity::Wpa => "WPA",
                    WifiSecurity::Wep => "WEP",
                    WifiSecurity::None => "nopass",
                };
                let mut out = format!("WIFI:T:{kind};S:{};", wifi_escape(ssid));
                if *security != WifiSecurity::None {
                    if password.is_empty() {
                        return Err("Enter the Wi-Fi password, or choose an open network.".into());
                    }
                    out.push_str(&format!("P:{};", wifi_escape(password)));
                }
                if *hidden {
                    out.push_str("H:true;");
                }
                out.push(';');
                out
            }
            QrContent::Contact {
                name,
                phone,
                email,
                organisation,
            } => {
                let name = required(name, "contact's name")?;
                let (given, family) = match name.rsplit_once(' ') {
                    Some((given, family)) => (given.trim(), family),
                    None => (name, ""),
                };
                let mut lines = vec![
                    "BEGIN:VCARD".to_string(),
                    "VERSION:3.0".to_string(),
                    format!("N:{};{};;;", vcard_escape(family), vcard_escape(given)),
                    format!("FN:{}", vcard_escape(name)),
                ];
                if !organisation.trim().is_empty() {
                    lines.push(format!("ORG:{}", vcard_escape(organisation.trim())));
                }
                if !phone.trim().is_empty() {
                    lines.push(format!("TEL:{}", phone_number(phone)?));
                }
                if !email.trim().is_empty() {
                    lines.push(format!("EMAIL:{}", email_address(email)?));
                }
                lines.push("END:VCARD".into());
                lines.join("\r\n")
            }
            QrContent::Geo {
                latitude,
                longitude,
            } => {
                let lat = coordinate(latitude, "latitude", 90)?;
                let lon = coordinate(longitude, "longitude", 180)?;
                format!("geo:{lat},{lon}")
            }
            QrContent::Mecard { name, phone, email } => {
                let name = required(name, "contact's name")?;
                if name.chars().any(char::is_control) || email.chars().any(char::is_control) {
                    return Err("MeCard fields must be on one line.".into());
                }
                let mut card = format!("MECARD:N:{};", wifi_escape(name));
                if !phone.trim().is_empty() {
                    card.push_str(&format!("TEL:{};", phone_number(phone)?));
                }
                if !email.trim().is_empty() {
                    card.push_str(&format!("EMAIL:{};", wifi_escape(email_address(email)?)));
                }
                card.push(';');
                card
            }
            QrContent::Phone { number } => format!("tel:{}", phone_number(number)?),
            QrContent::Sms { number, message } => {
                format!("SMSTO:{}:{}", phone_number(number)?, message.trim())
            }
            QrContent::Email {
                address,
                subject,
                body,
            } => {
                let mut out = format!("mailto:{}", email_address(address)?);
                let mut query = Vec::new();
                if !subject.trim().is_empty() {
                    query.push(format!("subject={}", percent(subject.trim())));
                }
                if !body.trim().is_empty() {
                    query.push(format!("body={}", percent(body.trim())));
                }
                if !query.is_empty() {
                    out.push('?');
                    out.push_str(&query.join("&"));
                }
                out
            }
        })
    }
}

/// RFC 5870 decimal degrees: an optional minus sign, digits and an optional fraction.
fn coordinate<'a>(text: &'a str, name: &str, limit: u16) -> Result<&'a str, String> {
    let text = required(text, name)?;
    if has_placeholder(text) {
        return Ok(text);
    }
    let magnitude = text.strip_prefix('-').unwrap_or(text);
    let (whole, fraction) = magnitude
        .split_once('.')
        .map_or((magnitude, None), |(w, f)| (w, Some(f)));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let in_range = whole.parse::<u16>().is_ok_and(|n| {
        n < limit || (n == limit && fraction.is_none_or(|f| f.bytes().all(|b| b == b'0')))
    });
    if !digits(whole)
        || whole.len() > limit.ilog10() as usize + 1
        || fraction.is_some_and(|f| !digits(f))
        || !in_range
    {
        return Err(format!(
            "Enter {name} in decimal degrees between −{limit} and {limit}."
        ));
    }
    Ok(text)
}

fn required<'a>(value: &'a str, what: &str) -> Result<&'a str, String> {
    if value.trim().is_empty() {
        Err(format!("Enter the {what}."))
    } else {
        Ok(value.trim())
    }
}

/// Wi-Fi QR fields escape `\ ; , : "` with a backslash.
fn wifi_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | ';' | ',' | ':' | '"') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// vCard text values escape backslashes, commas, semicolons and line breaks.
fn vcard_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | ',' | ';' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => {}
            _ => out.push(c),
        }
    }
    out
}

/// Validate field templates after resolving the variant.
fn has_placeholder(text: &str) -> bool {
    crate::fields::tokens(text).next().is_some()
}

fn phone_number(text: &str) -> Result<String, String> {
    let number: String = text
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '(' | ')' | '.'))
        .collect();
    if has_placeholder(&number) {
        return Ok(number);
    }
    let digits = number.strip_prefix('+').unwrap_or(&number);
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err("A phone number takes digits, spaces, dashes and a leading +.".into());
    }
    Ok(number)
}

fn email_address(text: &str) -> Result<&str, String> {
    let address = text.trim();
    if has_placeholder(address) {
        return Ok(address);
    }
    match address.split_once('@') {
        Some((user, host))
            if !user.is_empty() && host.contains('.') && !address.contains(char::is_whitespace) =>
        {
            Ok(address)
        }
        _ => Err("Enter an email address like name@example.com.".into()),
    }
}

/// Percent-encodes everything but RFC 3986's unreserved characters.
fn percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_follow_the_common_formats() {
        let wifi = QrContent::Wifi {
            ssid: "Cafe;Guest".into(),
            password: "p:ss\"1".into(),
            security: WifiSecurity::Wpa,
            hidden: true,
        };
        assert_eq!(
            wifi.payload().unwrap(),
            r#"WIFI:T:WPA;S:Cafe\;Guest;P:p\:ss\"1;H:true;;"#
        );
        let open = QrContent::Wifi {
            ssid: "Lobby".into(),
            password: String::new(),
            security: WifiSecurity::None,
            hidden: false,
        };
        assert_eq!(open.payload().unwrap(), "WIFI:T:nopass;S:Lobby;;");
        let card = QrContent::Contact {
            name: "Ada Lovelace".into(),
            phone: "+44 20 7946 0000".into(),
            email: "ada@example.com".into(),
            organisation: "Analytical, Ltd".into(),
        };
        assert_eq!(
            card.payload().unwrap(),
            "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Lovelace;Ada;;;\r\nFN:Ada Lovelace\r\nORG:Analytical\\, Ltd\r\nTEL:+442079460000\r\nEMAIL:ada@example.com\r\nEND:VCARD"
        );
        let mail = QrContent::Email {
            address: "orders@example.com".into(),
            subject: "Batch 12 & 13".into(),
            body: String::new(),
        };
        assert_eq!(
            mail.payload().unwrap(),
            "mailto:orders@example.com?subject=Batch%2012%20%26%2013"
        );
        let sms = QrContent::Sms {
            number: "0400 000 000".into(),
            message: "Ready".into(),
        };
        assert_eq!(sms.payload().unwrap(), "SMSTO:0400000000:Ready");
        let url = QrContent::Url {
            url: "example.com/jar".into(),
        };
        assert_eq!(url.payload().unwrap(), "https://example.com/jar");
    }

    #[test]
    fn helpers_reject_missing_or_malformed_fields() {
        assert!(QrContent::blank("wifi").unwrap().payload().is_err());
        let phone = QrContent::Phone {
            number: "call me".into(),
        };
        assert!(phone.payload().is_err());
        let email = QrContent::Email {
            address: "nobody".into(),
            subject: String::new(),
            body: String::new(),
        };
        assert!(email.payload().is_err());
        for kind in QR_HELPERS {
            assert_eq!(QrContent::blank(kind).unwrap().kind(), kind);
        }
    }

    #[test]
    fn placeholders_are_filled_before_escaping() {
        let wifi = QrContent::Wifi {
            ssid: "{name}".into(),
            password: "{detail}".into(),
            security: WifiSecurity::Wpa,
            hidden: false,
        };
        let filled = wifi.resolved("Shop;1", "pa,ss").payload().unwrap();
        assert_eq!(filled, r"WIFI:T:WPA;S:Shop\;1;P:pa\,ss;;");
        // Placeholders pass the field checks until a variant fills them in.
        let phone = QrContent::Phone {
            number: "{detail}".into(),
        };
        assert_eq!(phone.payload().unwrap(), "tel:{detail}");
        assert!(phone.resolved("A", "not a number").payload().is_err());
        assert_eq!(
            phone.resolved("A", "+61 400 000 000").payload().unwrap(),
            "tel:+61400000000"
        );
    }

    #[test]
    fn levels_parse_from_letters_and_names() {
        assert_eq!(QrEcc::parse("h"), Some(QrEcc::High));
        assert_eq!(QrEcc::parse("Quartile"), Some(QrEcc::Quartile));
        assert_eq!(QrEcc::parse("x"), None);
        assert_eq!(QrEcc::default(), QrEcc::Medium);
    }
}
