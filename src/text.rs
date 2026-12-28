//! The words the app shows. The code holds them in English, and that text is
//! also what a translation is looked up by, so every text that is shown goes
//! through here. So far there are no translations.

use std::fmt::Display;

/// `text` in the language of the interface.
pub fn tr(text: &'static str) -> &'static str {
    text
}

/// `text` in the language of the interface, with `values` in the places
/// marked {0}, {1} and so on. They are numbered as another language may
/// need them in another order.
pub fn tr_with(text: &'static str, values: &[&dyn Display]) -> String {
    let mut rest = tr(text);
    let mut filled = String::with_capacity(rest.len() + 16 * values.len());
    // In one pass, so that a value which itself has a "{0}" in it, as a
    // film's name may, is left alone.
    while let Some(open) = rest.find('{') {
        let (before, mark) = rest.split_at(open);
        filled.push_str(before);
        let value = mark.find('}').and_then(|close| {
            let place: usize = mark[1..close].parse().ok()?;
            Some((close, values.get(place)?))
        });
        if let Some((close, value)) = value {
            filled.push_str(&value.to_string());
            rest = &mark[close + 1..];
        } else {
            filled.push('{');
            rest = &mark[1..];
        }
    }
    filled.push_str(rest);
    filled
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The day in one of the server's times, such as
/// "1961-04-02T00:00:00.0000000Z", written out.
pub fn date(time: &str) -> Option<String> {
    let mut parts = time.split('T').next()?.splitn(3, '-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    let month = tr(MONTHS.get(month.checked_sub(1)?)?);
    Some(tr_with("{0} {1} {2}", &[&day, &month, &year]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_written_out() {
        let written = date("1961-04-02T00:00:00.0000000Z");
        assert_eq!(written.as_deref(), Some("2 April 1961"));
        assert_eq!(date("1961-13-02T00:00:00Z"), None);
        assert_eq!(date("1961-00-02"), None);
        assert_eq!(date("soon"), None);
    }

    #[test]
    fn values_go_where_their_number_is() {
        assert_eq!(tr_with("{0} of {1}", &[&2, &6]), "2 of 6");
        assert_eq!(tr_with("von {1} sind {0} da", &[&2, &6]), "von 6 sind 2 da");
        assert_eq!(
            tr_with("Results for \"{0}\"", &[&"{0} {1}"]),
            "Results for \"{0} {1}\""
        );
        assert_eq!(tr_with("no {place} here {7", &[&1]), "no {place} here {7");
        assert_eq!(tr_with("nothing", &[]), "nothing");
    }
}
