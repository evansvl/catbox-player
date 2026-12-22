//! Taking apart lists of names that tags have as one text.

/// Names with a separator inside that are still one name, in lower case.
const WHOLE: [&str; 16] = [
    "10,000 maniacs",
    "angus & julia stone",
    "blood, sweat & tears",
    "bob marley & the wailers",
    "crosby, stills & nash",
    "crosby, stills, nash & young",
    "daryl hall & john oates",
    "earth, wind & fire",
    "emerson, lake & palmer",
    "hall & oates",
    "kool & the gang",
    "mumford & sons",
    "nick cave & the bad seeds",
    "peter, paul & mary",
    "simon & garfunkel",
    "tyler, the creator",
];

const BETWEEN: [&str; 14] = [
    ",",
    " & ",
    " x ",
    " × ",
    " / ",
    " feat. ",
    " feat ",
    " ft. ",
    " ft ",
    " featuring ",
    " (feat. ",
    " (ft. ",
    " vs. ",
    " vs ",
];

/// Adds a name unless it is there already, maybe in other letters.
fn add<'a>(names: &mut Vec<&'a str>, name: &'a str) {
    let name = name.trim();
    if !name.is_empty() && !names.iter().any(|n| same(n, name)) {
        names.push(name);
    }
}

/// Whether two names differ at most in upper and lower case.
pub fn same(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

fn split<'a>(text: &'a str, names: &mut Vec<&'a str>) {
    // Whoever writes semicolons means them, and nothing else, as separators.
    if text.contains(';') {
        text.split(';').for_each(|name| add(names, name));
        return;
    }
    let mut rest = text.trim();
    while !rest.is_empty() {
        // Only ASCII letters change, so that places stay the same.
        let lower = rest.to_ascii_lowercase();
        let whole = WHOLE.iter().filter(|name| lower.starts_with(**name));
        let skip = whole.map(|name| name.len()).max().unwrap_or(0);
        let next = BETWEEN
            .iter()
            .filter_map(|s| Some((skip + lower[skip..].find(s)?, s.len())))
            .min_by_key(|(at, len)| (*at, std::cmp::Reverse(*len)));
        let Some((at, len)) = next else {
            add(names, closed(rest));
            return;
        };
        add(names, closed(&rest[..at]));
        rest = rest[at + len..].trim_start();
    }
}

/// Without the bracket left over from "A (feat. B)".
fn closed(name: &str) -> &str {
    match name.strip_suffix(')') {
        Some(inside) if !name.contains('(') => inside,
        _ => name,
    }
}

/// Guests named in a title, as in "Song (feat. B)".
fn guests(title: &str) -> Option<&str> {
    let lower = title.to_ascii_lowercase();
    let (at, len) = ["feat. ", "ft. ", "featuring "]
        .iter()
        .filter_map(|mark| Some((lower.find(mark)?, mark.len())))
        .min()?;
    if !title[..at].ends_with([' ', '(', '[']) {
        return None;
    }
    let rest = &title[at + len..];
    let end = rest.find(['(', ')', '[', ']']).unwrap_or(rest.len());
    Some(&rest[..end])
}

/// Everyone who takes part in a track; the main artist comes first.
pub(crate) fn artists<'a>(artist: Option<&'a str>, title: &'a str) -> Vec<&'a str> {
    let mut names = Vec::new();
    split(artist.unwrap_or_default(), &mut names);
    if let Some(guests) = guests(title) {
        split(guests, &mut names);
    }
    names
}

pub(crate) fn genres(text: &str) -> Vec<&str> {
    let mut names = Vec::new();
    text.split([';', ',', '/', '|', '\0'])
        .for_each(|name| add(&mut names, name));
    names
}

/// A word to look for, and the one field it has to be in, if any.
#[derive(Debug, PartialEq)]
pub(crate) struct Word {
    pub field: Option<Field>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Field {
    Title,
    Artist,
    Album,
    Genre,
}

/// Takes a search apart: `night genre:rock artist:"the band"`.
pub(crate) fn words(query: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let mut rest = query.trim_start();
    while !rest.is_empty() {
        let mut field = None;
        for (name, kind) in [
            ("title:", Field::Title),
            ("artist:", Field::Artist),
            ("album:", Field::Album),
            ("genre:", Field::Genre),
        ] {
            if rest.get(..name.len()).is_some_and(|s| same(s, name)) {
                field = Some(kind);
                rest = &rest[name.len()..];
                break;
            }
        }
        let (text, after) = match rest.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"').unwrap_or((quoted, "")),
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        // Nothing has been typed after "genre:" yet.
        if !text.is_empty() {
            let text = text.to_lowercase();
            words.push(Word { field, text });
        }
        rest = after.trim_start();
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_artists_are_told_apart() {
        for (artist, title, expected) in [
            ("A", "Song", &["A"][..]),
            ("A, B & C", "Song", &["A", "B", "C"]),
            ("A feat. B", "Song", &["A", "B"]),
            ("A (feat. B)", "Song", &["A", "B"]),
            ("A x B", "Song", &["A", "B"]),
            ("A Ft. B, a", "Song", &["A", "B"]),
            ("Кино, Ёлка", "Песня", &["Кино", "Ёлка"]),
            ("A", "Song (feat. B & C) [Remix]", &["A", "B", "C"]),
            ("A", "Song ft. B", &["A", "B"]),
            ("A", "Defeat. Again", &["A"]),
            ("AC/DC", "Song", &["AC/DC"]),
            ("Lil Nas X", "Song", &["Lil Nas X"]),
            (
                "Rocky, Tyler, The Creator & B",
                "Song",
                &["Rocky", "Tyler, The Creator", "B"],
            ),
            ("Simon & Garfunkel", "Song", &["Simon & Garfunkel"]),
            ("This, That & Co;", "Song", &["This, That & Co"]),
            ("One; Two & Three", "Song", &["One", "Two & Three"]),
            ("", "Song", &[]),
        ] {
            assert_eq!(artists(Some(artist), title), expected, "{artist} – {title}");
        }
    }

    #[test]
    fn genres_are_told_apart() {
        assert_eq!(genres("Hip-Hop/Rap; rap, R&B"), ["Hip-Hop", "Rap", "R&B"]);
        assert!(genres(" ; ").is_empty());
    }

    #[test]
    fn searches_can_name_a_field() {
        let found: Vec<_> = words("Night genre:\"Hip Hop\" ARTIST:Кино album:")
            .into_iter()
            .map(|w| (w.field, w.text))
            .collect();
        let expected = [
            (None, "night"),
            (Some(Field::Genre), "hip hop"),
            (Some(Field::Artist), "кино"),
        ];
        assert_eq!(found, expected.map(|(f, t)| (f, t.to_owned())));
    }
}
