//! The parser never panics, gives the same answer however the input is split,
//! and accepts nothing that `httparse` refuses or reads differently.
#![no_main]

use libfuzzer_sys::fuzz_target;
use perilune_core::Limits;
use perilune_core::parse::{Head, HeadParser, ParseError};

fn feed(input: &[u8], ends: impl Iterator<Item = usize>) -> Result<Option<Head>, ParseError> {
    let mut parser = HeadParser::new(Limits::DEFAULT);
    for end in ends {
        match parser.advance(&input[..end]) {
            Ok(None) => {}
            done => return done,
        }
    }
    Ok(None)
}

fuzz_target!(|data: &[u8]| {
    let Some((&cut, input)) = data.split_first() else { return };
    let whole = feed(input, std::iter::once(input.len()));
    assert_eq!(feed(input, 0..=input.len()), whole);
    let step = cut as usize + 1;
    assert_eq!(feed(input, (0..input.len()).step_by(step).chain([input.len()])), whole);

    let Ok(Some(head)) = whole else { return };
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut other = httparse::Request::new(&mut headers);
    let len = match other.parse(input) {
        Ok(httparse::Status::Complete(len)) => len,
        // httparse knows only minor versions 0 and 1.
        Err(httparse::Error::Version) => return,
        r => panic!("httparse disagrees: {r:?}"),
    };
    assert_eq!(len, head.len);
    assert_eq!(other.method, Some(head.method.as_str()));
    let end = head.query.as_ref().unwrap_or(&head.path).end;
    let start = head.authority.as_ref().unwrap_or(&head.path).start;
    let target = std::str::from_utf8(&input[start..end]).unwrap();
    assert!(other.path.unwrap().ends_with(target));
    let find = |name: &str| -> Vec<&[u8]> {
        let named = other.headers.iter().filter(|h| h.name.eq_ignore_ascii_case(name));
        named.map(|h| h.value).collect()
    };
    let lengths = find("content-length");
    assert!(lengths.len() <= 1);
    let length =
        lengths.first().map_or(0, |v| std::str::from_utf8(v).unwrap().trim().parse().unwrap());
    assert_eq!(length, head.content_length);
    assert_eq!(find("transfer-encoding").len(), 0);
});
