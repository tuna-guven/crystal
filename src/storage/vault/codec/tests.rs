//! Tests of `vault::codec` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use proptest::prelude::*;

use super::*;

/// A note's plain parts: id, folder, title, created, modified, body.
type Raw = ([u8; 16], String, String, u64, u64, String);

fn note(raw: &Raw) -> Note {
    let (id, folder, title, created, modified, body) = raw;
    Note {
        id: NoteId::from_bytes(*id),
        folder: text(folder),
        title: text(title),
        created: *created,
        modified: *modified,
        body: text(body),
    }
}

fn same(note: &Note, raw: &Raw) -> bool {
    let (id, folder, title, created, modified, body) = raw;
    note.id.as_bytes() == id
        && note.folder.as_str() == folder
        && note.title.as_str() == title
        && note.created == *created
        && note.modified == *modified
        && note.body.as_str() == body
}

fn sample() -> Vec<Raw> {
    vec![
        (
            [1; 16],
            "work/projects".into(),
            "Title".into(),
            10,
            20,
            "Body with [[link]], #tag and ünïcode".into(),
        ),
        (
            [2; 16],
            String::new(),
            "Other".into(),
            0,
            u64::MAX,
            String::new(),
        ),
    ]
}

fn contents(raw: &[Raw]) -> VaultContents {
    VaultContents {
        vault_id: VaultId::from_bytes([7; 32]),
        generation: 3,
        notes: raw.iter().map(note).collect(),
    }
}

fn encoded(raw: &[Raw]) -> Zeroizing<Vec<u8>> {
    encode(&contents(raw)).unwrap()
}

/// Format-2 bytes for `raw` without encode's checks, to test that
/// decode enforces them on its own (a planted vault skips our encoder).
fn unchecked(raw: &[Raw]) -> Vec<u8> {
    let notes: Vec<Note> = raw.iter().map(note).collect();
    let wire = WireVault {
        vault_id: [7; 32],
        generation: 3,
        notes: notes.iter().map(WireNote::borrow).collect::<Vec<_>>(),
    };
    postcard::to_allocvec(&(FORMAT, &wire)).unwrap()
}

fn one(folder: &str, title: &str, body: &str) -> Raw {
    ([1; 16], folder.into(), title.into(), 0, 0, body.into())
}

/// A format-1 vault, as Crystal wrote it before format 2.
#[derive(Serialize)]
struct V1Note<'a> {
    id: [u8; 16],
    title: &'a str,
    tags: Vec<&'a str>,
    created: u64,
    modified: u64,
    body: &'a str,
}

fn v1(notes: &[V1Note<'_>]) -> Vec<u8> {
    let wire = WireVault {
        vault_id: [7; 32],
        generation: 3,
        notes: notes.iter().collect::<Vec<_>>(),
    };
    postcard::to_allocvec(&(1u16, &wire)).unwrap()
}

fn v1_note<'a>(id: u8, title: &'a str, tags: Vec<&'a str>, body: &'a str) -> V1Note<'a> {
    V1Note {
        id: [id; 16],
        title,
        tags,
        created: 1,
        modified: 2,
        body,
    }
}

/// Titles that pass the name rules, for the property test.
fn title() -> impl Strategy<Value = String> {
    "[A-Za-z0-9ü日][A-Za-z0-9ü日 .-]{0,30}[A-Za-z0-9ü日]"
}

proptest! {
    // docs/development/testing.md "Round-trip properties": any valid
    // vault, including non-ASCII text, comes back exactly as it went in.
    #[test]
    fn round_trip(
        vault_id in any::<[u8; 32]>(),
        generation in any::<u64>(),
        raw in prop::collection::vec(
            (
                any::<[u8; 16]>(),
                prop::sample::select(vec!["", "work", "work/projects", "日本"]),
                title(),
                any::<u64>(),
                any::<u64>(),
                any::<String>(),
            ),
            0..8,
        ),
    ) {
        // Ids and names must be unique; drop repeats.
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        let raw: Vec<Raw> = raw
            .into_iter()
            .filter(|r| ids.insert(r.0) && names.insert(name::unique_key(r.1, &r.2)))
            .map(|(id, f, t, c, m, b)| (id, f.to_owned(), t, c, m, b))
            .collect();
        let vault = VaultContents {
            vault_id: VaultId::from_bytes(vault_id),
            generation,
            notes: raw.iter().map(note).collect(),
        };
        let back = decode(&encode(&vault).unwrap()).unwrap();
        prop_assert_eq!(back.vault_id, vault.vault_id);
        prop_assert_eq!(back.generation, generation);
        prop_assert_eq!(back.notes.len(), raw.len());
        for (n, r) in back.notes.iter().zip(&raw) {
            prop_assert!(same(n, r));
        }
    }
}

#[test]
fn empty_vault_round_trips() {
    let back = decode(&encoded(&[])).unwrap();
    assert!(back.notes.is_empty());
    assert_eq!(back.generation, 3);
}

// The exact bytes of a small vault. A change here is a format change:
// it needs a new FORMAT number and a decision record.
#[test]
fn golden_bytes() {
    let bytes = encoded(&[([1; 16], "f".into(), "T".into(), 1, 2, "B".into())]);
    let mut expected = vec![0x02]; // format 2
    expected.extend([7; 32]); // vault_id
    expected.push(0x03); // generation
    expected.push(0x01); // one note
    expected.extend([1; 16]); // id
    expected.extend([0x01, b'f']); // folder
    expected.extend([0x01, b'T']); // title
    expected.extend([0x01, 0x02]); // created, modified
    expected.extend([0x01, b'B']); // body
    assert_eq!(bytes[..], expected[..]);
}

// Format 1's exact bytes (its golden test before format 2) still
// decode: an empty folder, the tag moved into the body.
#[test]
fn format_1_golden_bytes_still_decode() {
    let mut v1 = vec![0x01]; // format 1
    v1.extend([7; 32]); // vault_id
    v1.push(0x03); // generation
    v1.push(0x01); // one note
    v1.extend([1; 16]); // id
    v1.extend([0x01, b'T']); // title
    v1.extend([0x01, 0x01, b'a']); // one tag
    v1.extend([0x01, 0x02]); // created, modified
    v1.extend([0x01, b'B']); // body
    let back = decode(&v1).unwrap();
    let n = &back.notes[0];
    assert_eq!(
        (n.folder.as_str(), n.title.as_str(), n.body.as_str()),
        ("", "T", "B\n\n#a")
    );
    assert_eq!((n.created, n.modified, back.generation), (1, 2, 3));
    // Written back, it is format 2.
    assert_eq!(encode(&back).unwrap()[0], 0x02);
}

#[test]
fn format_1_tags_join_the_body() {
    let back = decode(&v1(&[
        v1_note(1, "None", vec![], "text"),
        v1_note(2, "Only tags", vec!["x", "y/z"], ""),
        v1_note(3, "Both", vec!["x"], "text"),
    ]))
    .unwrap();
    let bodies: Vec<&str> = back.notes.iter().map(|n| n.body.as_str()).collect();
    assert_eq!(bodies, ["text", "#x #y/z", "text\n\n#x"]);
}

// A format-1 note whose title breaks the name rules, or two whose
// titles now collide, are refused: nothing is renamed silently.
#[test]
fn format_1_must_meet_the_name_rules() {
    assert_eq!(
        decode(&v1(&[v1_note(1, "a/b", vec![], "")])).err(),
        Some(CodecError::Name(NameError::BadCharacter))
    );
    assert_eq!(
        decode(&v1(&[v1_note(1, "", vec![], "")])).err(),
        Some(CodecError::Name(NameError::Empty))
    );
    assert_eq!(
        decode(&v1(&[
            v1_note(1, "Same", vec![], ""),
            v1_note(2, "same", vec![], "")
        ]))
        .err(),
        Some(CodecError::DuplicateName)
    );
    let many: Vec<&str> = vec!["x"; V1_MAX_TAGS_PER_NOTE + 1];
    assert_eq!(
        decode(&v1(&[v1_note(1, "T", many, "")])).err(),
        Some(CodecError::TooManyTags)
    );
}

// VERSION 1 with a format-2 blob is refused; format 1 under VERSION 2
// (a vault not saved since) is fine.
#[test]
fn blob_format_must_not_exceed_version() {
    let v2 = encoded(&sample());
    assert_eq!(
        decode_at_most(&v2, 1).err(),
        Some(CodecError::NewerThanVersion)
    );
    assert!(decode_at_most(&v2, 2).is_ok());
    let v1 = v1(&[v1_note(1, "T", vec![], "")]);
    assert!(decode_at_most(&v1, 1).is_ok() && decode_at_most(&v1, 2).is_ok());
}

#[test]
fn unknown_format_is_refused_first() {
    for format in [0u16, 3, 300, u16::MAX] {
        let mut bytes = postcard::to_allocvec(&format).unwrap();
        // Whatever follows, even garbage, is never parsed.
        bytes.extend([0xff; 8]);
        assert_eq!(
            decode(&bytes).err(),
            Some(CodecError::UnknownFormat),
            "{format}"
        );
    }
}

// Every cut-off version of an encoding is refused, never read as a
// shorter but valid vault.
#[test]
fn truncated_input_is_refused() {
    let bytes = encoded(&sample());
    for len in 0..bytes.len() {
        let err = decode(&bytes[..len]).err();
        assert_eq!(err, Some(CodecError::CutShort), "length {len}");
    }
}

#[test]
fn trailing_bytes_are_refused() {
    let mut bytes = encoded(&sample()).to_vec();
    bytes.push(0);
    assert_eq!(decode(&bytes).err(), Some(CodecError::TrailingBytes));
}

#[test]
fn invalid_utf8_is_refused() {
    let mut bytes = encoded(&[one("", "ab", "")]).to_vec();
    let at = bytes.windows(2).position(|w| w == b"ab").unwrap();
    bytes[at] = 0xff;
    assert_eq!(decode(&bytes).err(), Some(CodecError::BadUtf8));
}

#[test]
fn duplicate_ids_and_names_are_refused() {
    let mut other = one("", "b", "");
    other.0 = [1; 16];
    let ids = [one("", "a", ""), other];
    assert_eq!(
        decode(&unchecked(&ids)).err(),
        Some(CodecError::DuplicateId)
    );
    assert_eq!(encode(&contents(&ids)).err(), Some(CodecError::DuplicateId));

    let mut second = one("Work", "ROADMAP", "");
    second.0 = [2; 16];
    let names = [one("work", "Roadmap", ""), second];
    assert_eq!(
        decode(&unchecked(&names)).err(),
        Some(CodecError::DuplicateName)
    );
    assert_eq!(
        encode(&contents(&names)).err(),
        Some(CodecError::DuplicateName)
    );

    // The same title in two folders is fine.
    let mut elsewhere = one("home", "Roadmap", "");
    elsewhere.0 = [2; 16];
    assert!(decode(&encoded(&[one("work", "Roadmap", ""), elsewhere])).is_ok());
}

// Name rules and the body limit: refused by decode (planted input) and
// by encode (never written).
#[test]
fn names_and_limits() {
    let body = "b".repeat(MAX_BODY_BYTES);
    assert!(decode(&encoded(&[one("", "T", &body)])).is_ok());
    let over: [(Raw, CodecError); 5] = [
        (one("", "T", &format!("{body}b")), CodecError::FieldTooLong),
        (one("", "", ""), CodecError::Name(NameError::Empty)),
        (
            one("", "a#b", ""),
            CodecError::Name(NameError::BadCharacter),
        ),
        (one("/abs", "T", ""), CodecError::Name(NameError::Empty)),
        (one("a/../b", "T", ""), CodecError::Name(NameError::BadForm)),
    ];
    for (raw, err) in over {
        let raw = [raw];
        assert_eq!(decode(&unchecked(&raw)).err(), Some(err));
        assert_eq!(encode(&contents(&raw)).err(), Some(err));
    }
}

#[test]
fn note_count_limit() {
    let raw: Vec<Raw> = (0..=MAX_NOTES as u32)
        .map(|i| {
            let mut id = [0; 16];
            id[..4].copy_from_slice(&i.to_le_bytes());
            (id, String::new(), format!("n{i}"), 0, 0, String::new())
        })
        .collect();
    let err = decode(&unchecked(&raw)).err();
    assert_eq!(err, Some(CodecError::TooManyNotes));
    assert_eq!(
        encode(&contents(&raw)).err(),
        Some(CodecError::TooManyNotes)
    );
    assert_eq!(
        decode(&encoded(&raw[..MAX_NOTES])).unwrap().notes.len(),
        MAX_NOTES
    );
}

// Errors carry no input: neither note text nor bytes.
#[test]
fn errors_never_show_content() {
    let mut bytes = encoded(&sample()).to_vec();
    bytes.push(b'x');
    let err = decode(&bytes).err().unwrap();
    let bad = decode(&unchecked(&[one("", "Title#", "")])).err().unwrap();
    for shown in [
        err.to_string(),
        format!("{err:?}"),
        bad.to_string(),
        format!("{bad:?}"),
    ] {
        assert!(
            !shown.contains("Title") && !shown.contains("link"),
            "{shown}"
        );
    }
}

// decision 0096: a varint that never ends is named as such.
#[test]
fn endless_number_is_named() {
    assert_eq!(decode(&[0xff; 8]).err(), Some(CodecError::BadNumber));
}

// decision 0096: postcard's errors map by variant to their own causes,
// and every codec error is one distinct sentence (found by mutation
// testing: no test read the mapping or the messages).
#[test]
fn each_codec_error_names_its_own_cause() {
    use postcard::Error as P;
    assert_eq!(
        decode_failed(&P::DeserializeUnexpectedEnd),
        CodecError::CutShort
    );
    assert_eq!(decode_failed(&P::DeserializeBadUtf8), CodecError::BadUtf8);
    assert_eq!(
        decode_failed(&P::DeserializeBadVarint),
        CodecError::BadNumber
    );
    for e in [
        P::DeserializeBadBool,
        P::DeserializeBadChar,
        P::DeserializeBadOption,
        P::DeserializeBadEnum,
    ] {
        assert_eq!(decode_failed(&e), CodecError::BadValue);
    }
    assert_eq!(decode_failed(&P::SerdeDeCustom), CodecError::Malformed);

    let all = [
        CodecError::Encode("writing it"),
        CodecError::CutShort,
        CodecError::BadUtf8,
        CodecError::BadNumber,
        CodecError::BadValue,
        CodecError::Malformed,
        CodecError::TrailingBytes,
        CodecError::UnknownFormat,
        CodecError::TooManyNotes,
        CodecError::TooManyTags,
        CodecError::FieldTooLong,
        CodecError::DuplicateId,
        CodecError::Name(crate::notes::model::name::NameError::Empty),
        CodecError::DuplicateName,
        CodecError::NewerThanVersion,
    ];
    let messages: std::collections::HashSet<String> = all.iter().map(ToString::to_string).collect();
    assert_eq!(messages.len(), all.len());
    assert!(messages.iter().all(|m| !m.is_empty() && !m.contains('\n')));
}
