//! HS2-KXT6T5: keep recipients out of delivery records. docs/32 §32.7 says the delivery log
//! "never holds a title, body, recipient, or attachment", and every listing (REST, CLI, the
//! web Notifications page) reads that log. Notifiers name a failed recipient by position,
//! and [`redact`] removes any e-mail address or phone number a provider echoed back.

/// Replace each e-mail address with `[address]` and each phone number with `[number]`.
/// A phone number is a `+` followed by at least 7 digits, or any run of at least 10
/// digits; spaces, dots, dashes and parentheses may separate the digits. Shorter digit
/// runs (status codes, provider error codes, dates) stay.
pub fn redact(text: &str) -> String {
    redact_numbers(&redact_addresses(text))
}

fn redact_addresses(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        let is_part = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
        let start = rest[..at]
            .char_indices()
            .rev()
            .take_while(|&(_, c)| is_part(c))
            .last()
            .map_or(at, |(i, _)| i);
        let after = &rest[at + 1..];
        let domain_len = after
            .char_indices()
            .take_while(|&(_, c)| c.is_alphanumeric() || ".-".contains(c))
            .last()
            .map_or(0, |(i, c)| i + c.len_utf8());
        let domain = after[..domain_len].trim_end_matches(['.', '-']);
        if start < at && !domain.is_empty() {
            out.push_str(&rest[..start]);
            out.push_str("[address]");
            rest = &after[domain.len()..];
        } else {
            out.push_str(&rest[..=at]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn redact_numbers(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let plus = chars[i] == '+' && chars.get(i + 1).is_some_and(char::is_ascii_digit);
        let starts = plus
            || (chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_alphanumeric()))
            || (chars[i] == '(' && chars.get(i + 1).is_some_and(char::is_ascii_digit));
        if !starts {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        // Extend over digits and separators; end on the last digit.
        let mut end = i + 1;
        let mut last_digit = if chars[i].is_ascii_digit() { i + 1 } else { i };
        let mut digits = usize::from(chars[i].is_ascii_digit());
        while end < chars.len() {
            let c = chars[end];
            if c.is_ascii_digit() {
                digits += 1;
                last_digit = end + 1;
            } else if !" .-()".contains(c) {
                break;
            }
            end += 1;
        }
        let trailing_alnum = chars.get(last_digit).is_some_and(|c| c.is_alphanumeric());
        if !trailing_alnum && ((plus && digits >= 7) || digits >= 10) {
            out.push_str("[number]");
            i = last_digit;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn hs2_kxt6t5_redacts_addresses_and_phone_numbers() {
        assert_eq!(
            redact("Twilio refused the message (400): The 'To' number +15551234567 is not valid"),
            "Twilio refused the message (400): The 'To' number [number] is not valid"
        );
        assert_eq!(
            redact(
                "invalid recipient: ops.team+alerts@example.invalid; also BOB@Mail.Example.org."
            ),
            "invalid recipient: [address]; also [address]."
        );
        assert_eq!(redact("call +1 (555) 123-4567 now"), "call [number] now");
        assert_eq!(redact("call 555 123 4567 now"), "call [number] now");
        assert_eq!(
            redact("{\"to\":\"+447700900123\"}"),
            "{\"to\":\"[number]\"}"
        );
        assert_eq!(
            redact("relay ops@localhost refused"),
            "relay [address] refused"
        );
    }

    #[test]
    fn hs2_kxt6t5_keeps_codes_dates_and_plain_text() {
        for text in [
            "Twilio is unavailable (503): retry later",
            "error 21211 at 2026-11-01T10:00:00Z",
            "recipient 2 of 3: rejected",
            "@mention and trailing@",
            "",
        ] {
            assert_eq!(redact(text), text);
        }
    }
}
