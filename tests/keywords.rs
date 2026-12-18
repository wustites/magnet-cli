//! Structural validation for the reusable search-keyword library in
//! `testdata/search-keywords.csv`.
//!
//! These tests are deliberately offline: they pin the corpus shape the
//! documented shell/Python regression runners rely on (first row is the fixed
//! CJK regression term, keyword is column 2, categories and expectations come
//! from a closed set). Live expectations (`results`/`empty`/`either`) are
//! exercised by `scripts/test_keywords.py`, not here, because public indexes
//! drift.

const CSV: &str = include_str!("../testdata/search-keywords.csv");

const CATEGORIES: &[&str] = &[
    "cjk_exact",
    "cjk_name",
    "cjk_phrase",
    "cjk_traditional",
    "cjk_japanese",
    "cjk_mixed",
    "english",
    "english_phrase",
    "numeric",
    "version",
    "person",
    "catalog",
    "anime",
    "software",
    "special",
    "no_match",
    "movie",
    "tv",
    "music",
    "game",
    "book",
    "course",
    "documentary",
    "korean",
    "russian",
    "spanish",
    "arabic",
    "quality",
];

const EXPECTATIONS: &[&str] = &["results", "empty", "either"];

/// Minimal RFC 4180 reader: quoted fields, `""` escapes, LF or CRLF endings.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push(chars.next().unwrap());
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else {
            match c {
                '"' if field.is_empty() => in_quotes = true,
                ',' => row.push(std::mem::take(&mut field)),
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                '\r' => {}
                _ => field.push(c),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

fn library() -> Vec<Vec<String>> {
    parse_csv(CSV)
}

#[test]
fn keyword_library_has_expected_shape_and_first_entry_is_fixed() {
    let rows = library();
    assert_eq!(
        rows[0],
        ["category", "keyword", "purpose", "expect"],
        "header must stay category,keyword,purpose,expect (keyword is column 2 \
         for the documented awk/xargs extraction)"
    );
    let data = &rows[1..];
    assert!(
        data.len() >= 180,
        "expected at least 180 keywords for resource-richness runs, got {}",
        data.len()
    );
    assert_eq!(
        data[0][1], "子子西",
        "first entry is the fixed CJK regression term"
    );
    assert_eq!(data[0][0], "cjk_exact");
    for row in data {
        assert_eq!(
            row.len(),
            4,
            "every row must have exactly 4 columns: {row:?}"
        );
    }
}

#[test]
fn keyword_library_categories_expectations_and_uniqueness_are_valid() {
    let rows = library();
    let data = &rows[1..];
    let mut seen_keywords = std::collections::HashSet::new();
    let mut seen_categories = std::collections::HashSet::new();
    let mut counts = std::collections::HashMap::new();
    for row in data {
        let [category, keyword, purpose, expect] = [&row[0], &row[1], &row[2], &row[3]];
        assert!(
            CATEGORIES.contains(&category.as_str()),
            "unknown category {category}"
        );
        assert!(
            EXPECTATIONS.contains(&expect.as_str()),
            "unknown expect {expect} for {keyword}"
        );
        assert!(!keyword.is_empty(), "keyword must not be empty");
        assert_eq!(
            keyword.trim(),
            keyword.as_str(),
            "keyword must not have surrounding whitespace: {keyword:?}"
        );
        assert!(
            purpose.chars().count() >= 4,
            "purpose must explain the test intent: {keyword}"
        );
        assert!(
            seen_keywords.insert(keyword.to_lowercase()),
            "duplicate keyword: {keyword}"
        );
        seen_categories.insert(category.as_str());
        *counts.entry(expect.as_str()).or_insert(0usize) += 1;
    }
    for category in CATEGORIES {
        assert!(
            seen_categories.contains(category),
            "category {category} has no keywords in the library"
        );
    }
    assert!(
        counts.get("empty").copied().unwrap_or(0) >= 2,
        "library needs at least two no-results sentinels"
    );
    assert!(
        counts.get("results").copied().unwrap_or(0) >= 40,
        "library needs at least forty keywords expected to return results"
    );
}

#[test]
fn csv_parser_handles_quoted_fields() {
    // Guards the documented `"Skylar Vox"` quoting form in the corpus.
    let rows = parse_csv("a,\"b,c\",d\nx,\"y\"\"z\",w");
    assert_eq!(rows[0], ["a", "b,c", "d"]);
    assert_eq!(rows[1], ["x", "y\"z", "w"]);
}
