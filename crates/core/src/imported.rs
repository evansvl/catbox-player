//! What tracks on other sites are called, from what their uploaders wrote.

/// Artist and title. Most are named like "Artist - Title"; otherwise the
/// uploader is the artist.
pub fn names(title: &str, uploader: &str) -> (String, String) {
    let title = tidy(title);
    let halves = [" - ", " – ", " — "]
        .iter()
        .filter_map(|dash| title.split_once(dash))
        .min_by_key(|(first, _)| first.len());
    match halves.map(|(first, second)| (first.trim(), second.trim())) {
        Some((first, second)) if !first.is_empty() && !second.is_empty() => {
            (first.to_owned(), second.to_owned())
        }
        _ => (self::uploader(uploader), title),
    }
}

/// The artist whose channel it is.
pub fn uploader(name: &str) -> String {
    let name = name.trim_end_matches(" - Topic").trim_end_matches("VEVO");
    name.trim().to_owned()
}

/// Takes out "(Official Video)" and the like, but not "(Remix)".
fn tidy(title: &str) -> String {
    const NOISE: [&str; 16] = [
        "official",
        "video",
        "audio",
        "music",
        "lyric",
        "lyrics",
        "visualizer",
        "visualiser",
        "clip",
        "hd",
        "hq",
        "4k",
        "mv",
        "m/v",
        "клип",
        "официальный",
    ];
    let mut result = String::new();
    let mut rest = title;
    while let Some(start) = rest.find(['(', '[']) {
        let close = if rest[start..].starts_with('(') {
            ')'
        } else {
            ']'
        };
        let Some(length) = rest[start..].find(close) else {
            break;
        };
        let inside = rest[start + 1..start + length].to_lowercase();
        let mut words = inside.split_whitespace().peekable();
        let noise = words.peek().is_some() && words.all(|word| NOISE.contains(&word));
        let end = start + length + 1;
        result.push_str(&rest[..if noise { start } else { end }]);
        rest = &rest[end..];
    }
    result.push_str(rest);
    let words: Vec<_> = result.split_whitespace().collect();
    match words.is_empty() {
        true => title.trim().to_owned(),
        false => words.join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_tells_who_plays() {
        let is = |title, uploader, artist: &str, name: &str| {
            assert_eq!(names(title, uploader), (artist.into(), name.into()));
        };
        is(
            "Band - Song (Official Video) [4K]",
            "BandVEVO",
            "Band",
            "Song",
        );
        is(
            "Song (Slowed)",
            "Somebody - Topic",
            "Somebody",
            "Song (Slowed)",
        );
        is("(Official Video)", "BandVEVO", "Band", "(Official Video)");
        is(" - Song", "Band", "Band", "- Song");
    }
}
