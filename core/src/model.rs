//! Note types shared by every layer: geometry, anchors, validation and the serde contract.
//!
//! Coordinates are PDF user-space points, origin bottom-left, on the page as displayed
//! (after rotation). Only the UI converts them to pixels.
//!
//! The serde representation of these types is the export format. Renaming a field or a
//! [`NoteKind`] variant breaks data that has already been exported.

use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};

/// Note id, local to one database and not a global identity.
pub type NoteId = i64;

/// Lowercase hex SHA-256 of the PDF file's bytes.
pub type FileHash = String;

/// Newest version of the sidecar database schema, as stored in the database's `user_version`.
pub const SCHEMA_VERSION: i64 = 1;

/// A point on a page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PdfPoint {
    pub x: f32,
    pub y: f32,
}

/// A box on a page: `(x0, y0)` is its bottom-left corner and `(x1, y1)` its top-right.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// What a note is. The set is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoteKind {
    Note,
    Highlight,
    Question,
}

impl NoteKind {
    /// The lowercase name of this kind, for the database.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Note => "note",
            Self::Highlight => "highlight",
            Self::Question => "question",
        }
    }

    /// The kind with exactly this [`as_str`](Self::as_str) name, or `None`.
    ///
    /// To get a [`ModelError::UnknownKind`] instead, use `s.parse::<NoteKind>()`.
    #[expect(
        clippy::should_implement_trait,
        reason = "this signature is part of the module's contract; FromStr is also implemented"
    )]
    #[must_use]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "note" => Some(Self::Note),
            "highlight" => Some(Self::Highlight),
            "question" => Some(Self::Question),
            _ => None,
        }
    }
}

impl FromStr for NoteKind {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // Not recursive: the inherent `from_str` takes precedence over this trait method.
        Self::from_str(s).ok_or_else(|| ModelError::UnknownKind(s.to_owned()))
    }
}

/// Where a note is attached: one word on one page of one version of a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub file_hash: FileHash,
    pub page_index: usize,
    /// Index among all words on the page, in reading order.
    pub word_index: usize,
    pub line_index: usize,
    pub bbox: BBox,
    /// Not an identity on its own, because a word can repeat on a page.
    pub word_text: String,
    pub context_before: String,
    pub context_after: String,
}

/// A note attached to a word.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub id: NoteId,
    pub kind: NoteKind,
    /// Kept in [`normalize_tag`] form. Deserialization applies it; code that builds or
    /// edits a `Note` must call it.
    #[serde(default, deserialize_with = "deserialize_tag")]
    pub tag: Option<String>,
    pub body: String,
    pub anchor: Anchor,
    /// Unix seconds, UTC.
    pub created_at: i64,
    /// Unix seconds, UTC.
    pub updated_at: i64,
}

/// Everything that can go wrong with the model types.
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("unknown note kind: {0}")]
    UnknownKind(String),
    #[error("note body is required for {0:?}")]
    EmptyBody(NoteKind),
    #[error("anchor coordinates must be finite and ordered")]
    InvalidCoordinate,
    #[error("tag must be in normalize_tag form")]
    InvalidTag,
}

/// Trims and lowercases a tag, returning `None` if nothing is left.
#[must_use]
pub fn normalize_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_lowercase())
}

/// Checks that a note may be saved.
///
/// # Errors
///
/// Returns [`ModelError::EmptyBody`] if a [`NoteKind::Note`] or [`NoteKind::Question`]
/// has a body that is empty after trimming, and [`ModelError::InvalidCoordinate`] if any
/// anchor coordinate is NaN or infinite (SQLite would store NaN as NULL).
pub fn validate(note: &Note) -> Result<(), ModelError> {
    let body_required = match note.kind {
        NoteKind::Note | NoteKind::Question => true,
        NoteKind::Highlight => false,
    };
    if body_required && note.body.trim().is_empty() {
        return Err(ModelError::EmptyBody(note.kind));
    }
    let bbox = note.anchor.bbox;
    if ![bbox.x0, bbox.y0, bbox.x1, bbox.y1]
        .iter()
        .all(|v| v.is_finite())
        || bbox.x0 > bbox.x1
        || bbox.y0 > bbox.y1
    {
        return Err(ModelError::InvalidCoordinate);
    }
    if let Some(tag) = &note.tag {
        if normalize_tag(tag).as_deref() != Some(tag.as_str()) {
            return Err(ModelError::InvalidTag);
        }
    }
    Ok(())
}

fn deserialize_tag<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    let raw = Option::<String>::deserialize(deserializer)?;
    Ok(raw.as_deref().and_then(normalize_tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const KINDS: [(NoteKind, &str, &str); 3] = [
        // (kind, database name, serde name)
        (NoteKind::Note, "note", "note"),
        (NoteKind::Highlight, "highlight", "highlight"),
        (NoteKind::Question, "question", "question"),
    ];

    fn sample_note(kind: NoteKind, body: &str) -> Note {
        Note {
            id: 7,
            kind,
            tag: Some("in exam".to_owned()),
            body: body.to_owned(),
            anchor: Anchor {
                file_hash: "ab".repeat(32),
                page_index: 2,
                word_index: 41,
                line_index: 5,
                bbox: BBox {
                    x0: 72.0,
                    y0: 640.5,
                    x1: 110.25,
                    y1: 652.0,
                },
                word_text: "insulin".to_owned(),
                context_before: "هرمون".to_owned(),
                context_after: "lowers blood glucose".to_owned(),
            },
            created_at: 1_790_000_000,
            updated_at: 1_790_000_060,
        }
    }

    #[test]
    fn note_round_trips_through_serde() -> TestResult {
        let note = sample_note(NoteKind::Question, "Which cells secrete it?");

        let decoded = Note::deserialize(format::to_value(&note)?)?;

        // Destructured without `..`, so a new field cannot be left unchecked.
        let Note {
            id,
            kind,
            tag,
            body,
            anchor,
            created_at,
            updated_at,
        } = decoded;
        assert_eq!(id, note.id);
        assert_eq!(kind, note.kind);
        assert_eq!(tag, note.tag);
        assert_eq!(body, note.body);
        assert_eq!(anchor, note.anchor);
        assert_eq!(created_at, note.created_at);
        assert_eq!(updated_at, note.updated_at);
        Ok(())
    }

    #[test]
    fn serde_field_names_are_the_export_contract() -> TestResult {
        let note = format::to_value(&sample_note(NoteKind::Note, "body"))?;
        let point = format::to_value(&PdfPoint { x: 1.0, y: 2.0 })?;

        assert_eq!(
            note.keys(),
            [
                "id",
                "kind",
                "tag",
                "body",
                "anchor",
                "created_at",
                "updated_at"
            ]
        );
        let anchor = note.field("anchor").ok_or("anchor is missing")?;
        assert_eq!(
            anchor.keys(),
            [
                "file_hash",
                "page_index",
                "word_index",
                "line_index",
                "bbox",
                "word_text",
                "context_before",
                "context_after",
            ]
        );
        let bbox = anchor.field("bbox").ok_or("bbox is missing")?;
        assert_eq!(bbox.keys(), ["x0", "y0", "x1", "y1"]);
        assert_eq!(point.keys(), ["x", "y"]);
        Ok(())
    }

    #[test]
    fn every_kind_converts_both_ways() -> TestResult {
        for (kind, stored, exported) in KINDS {
            assert_eq!(kind.as_str(), stored);
            assert_eq!(NoteKind::from_str(stored), Some(kind), "{stored:?}");
            assert_eq!(stored.parse::<NoteKind>()?, kind);

            let value = format::to_value(&kind)?;
            assert_eq!(value, format::Value::Str(exported.to_owned()));
            assert_eq!(NoteKind::deserialize(value)?, kind);
        }
        Ok(())
    }

    #[test]
    fn unknown_kind_is_rejected() {
        for input in ["", "comment", "NOTE", " note", "note "] {
            assert_eq!(NoteKind::from_str(input), None, "{input:?}");
            let parsed = input.parse::<NoteKind>();
            assert!(
                matches!(&parsed, Err(ModelError::UnknownKind(s)) if s == input),
                "{input:?} gave {parsed:?}"
            );
        }
        let value = format::Value::Str("comment".to_owned());
        assert!(NoteKind::deserialize(value).is_err());
    }

    #[test]
    fn normalize_tag_trims_lowercases_and_drops_empty() {
        let expected = Some("in exam".to_owned());
        assert_eq!(normalize_tag(" In Exam "), expected);
        assert_eq!(normalize_tag("in exam"), expected);
        assert_eq!(normalize_tag(""), None);
        assert_eq!(normalize_tag(" \t\n"), None);
    }

    #[test]
    fn deserialized_tag_is_normalized() -> TestResult {
        for (raw, expected) in [(" In Exam ", Some("in exam")), ("   ", None)] {
            let mut note = sample_note(NoteKind::Note, "body");
            note.tag = Some(raw.to_owned());

            let decoded = Note::deserialize(format::to_value(&note)?)?;

            assert_eq!(decoded.tag.as_deref(), expected, "{raw:?}");
        }
        Ok(())
    }

    #[test]
    fn missing_tag_deserializes_as_none() -> TestResult {
        let mut value = format::to_value(&sample_note(NoteKind::Note, "body"))?;
        value.remove("tag");

        assert_eq!(Note::deserialize(value)?.tag, None);
        Ok(())
    }

    #[test]
    fn validate_rejects_blank_note_and_question_bodies() {
        for kind in [NoteKind::Note, NoteKind::Question] {
            for body in ["", " \t\n"] {
                let result = validate(&sample_note(kind, body));
                assert!(
                    matches!(result, Err(ModelError::EmptyBody(k)) if k == kind),
                    "{kind:?} {body:?} gave {result:?}"
                );
            }
        }
    }

    #[test]
    fn validate_accepts_blank_highlight_and_filled_bodies() -> TestResult {
        validate(&sample_note(NoteKind::Highlight, ""))?;
        validate(&sample_note(NoteKind::Highlight, "  "))?;
        validate(&sample_note(NoteKind::Note, "x"))?;
        validate(&sample_note(NoteKind::Question, "why?"))?;
        Ok(())
    }

    #[test]
    fn validate_rejects_non_finite_coordinates() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut note = sample_note(NoteKind::Highlight, "");
            note.anchor.bbox.x0 = bad;
            assert!(
                matches!(validate(&note), Err(ModelError::InvalidCoordinate)),
                "{bad} was accepted"
            );
        }
    }

    #[test]
    fn validate_rejects_unordered_bbox_and_unnormalized_tag() {
        let mut note = sample_note(NoteKind::Highlight, "");
        note.anchor.bbox.x0 = 200.0;
        assert!(matches!(
            validate(&note),
            Err(ModelError::InvalidCoordinate)
        ));
        let mut note = sample_note(NoteKind::Note, "x");
        note.tag = Some("In Exam".to_owned());
        assert!(matches!(validate(&note), Err(ModelError::InvalidTag)));
    }

    /// An in-memory serde format, so that the tests need no format crate.
    mod format {
        use std::fmt;

        use serde::de::value::MapDeserializer;
        use serde::de::{self, IntoDeserializer, Visitor};
        use serde::forward_to_deserialize_any;
        use serde::ser::{self, Impossible, Serialize};

        #[derive(Debug, PartialEq)]
        pub enum Value {
            Null,
            I64(i64),
            U64(u64),
            F32(f32),
            Str(String),
            Struct(Vec<(&'static str, Value)>),
        }

        impl Value {
            pub fn keys(&self) -> Vec<&'static str> {
                match self {
                    Self::Struct(fields) => fields.iter().map(|(key, _)| *key).collect(),
                    _ => Vec::new(),
                }
            }

            pub fn field(&self, name: &str) -> Option<&Value> {
                match self {
                    Self::Struct(fields) => {
                        fields.iter().find(|(key, _)| *key == name).map(|(_, v)| v)
                    }
                    _ => None,
                }
            }

            pub fn remove(&mut self, name: &str) {
                if let Self::Struct(fields) = self {
                    fields.retain(|(key, _)| *key != name);
                }
            }
        }

        pub fn to_value<T: Serialize>(input: &T) -> Result<Value, Error> {
            input.serialize(ValueSerializer)
        }

        #[derive(Debug)]
        pub struct Error(String);

        impl fmt::Display for Error {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl std::error::Error for Error {}

        impl ser::Error for Error {
            fn custom<T: fmt::Display>(message: T) -> Self {
                Self(message.to_string())
            }
        }

        impl de::Error for Error {
            fn custom<T: fmt::Display>(message: T) -> Self {
                Self(message.to_string())
            }
        }

        fn unsupported<T>(what: &str) -> Result<T, Error> {
            Err(Error(format!("test format does not support {what}")))
        }

        macro_rules! reject {
            ($($method:ident($($arg:ty),*) -> $ok:ty;)*) => {
                $(fn $method(self, $(_: $arg),*) -> Result<$ok, Error> {
                    unsupported(stringify!($method))
                })*
            };
        }

        struct ValueSerializer;

        impl ser::Serializer for ValueSerializer {
            type Ok = Value;
            type Error = Error;
            type SerializeSeq = Impossible<Value, Error>;
            type SerializeTuple = Impossible<Value, Error>;
            type SerializeTupleStruct = Impossible<Value, Error>;
            type SerializeTupleVariant = Impossible<Value, Error>;
            type SerializeMap = Impossible<Value, Error>;
            type SerializeStruct = Fields;
            type SerializeStructVariant = Impossible<Value, Error>;

            fn serialize_i64(self, v: i64) -> Result<Value, Error> {
                Ok(Value::I64(v))
            }
            fn serialize_u64(self, v: u64) -> Result<Value, Error> {
                Ok(Value::U64(v))
            }
            fn serialize_f32(self, v: f32) -> Result<Value, Error> {
                Ok(Value::F32(v))
            }
            fn serialize_str(self, v: &str) -> Result<Value, Error> {
                Ok(Value::Str(v.to_owned()))
            }
            fn serialize_none(self) -> Result<Value, Error> {
                Ok(Value::Null)
            }
            fn serialize_some<T: Serialize + ?Sized>(self, v: &T) -> Result<Value, Error> {
                v.serialize(self)
            }
            fn serialize_unit_variant(
                self,
                _: &'static str,
                _: u32,
                variant: &'static str,
            ) -> Result<Value, Error> {
                Ok(Value::Str(variant.to_owned()))
            }
            fn serialize_struct(self, _: &'static str, len: usize) -> Result<Fields, Error> {
                Ok(Fields(Vec::with_capacity(len)))
            }
            fn serialize_newtype_struct<T: Serialize + ?Sized>(
                self,
                _: &'static str,
                _: &T,
            ) -> Result<Value, Error> {
                unsupported("newtype structs")
            }
            fn serialize_newtype_variant<T: Serialize + ?Sized>(
                self,
                _: &'static str,
                _: u32,
                _: &'static str,
                _: &T,
            ) -> Result<Value, Error> {
                unsupported("newtype variants")
            }

            reject! {
                serialize_bool(bool) -> Value;
                serialize_i8(i8) -> Value;
                serialize_i16(i16) -> Value;
                serialize_i32(i32) -> Value;
                serialize_u8(u8) -> Value;
                serialize_u16(u16) -> Value;
                serialize_u32(u32) -> Value;
                serialize_f64(f64) -> Value;
                serialize_char(char) -> Value;
                serialize_bytes(&[u8]) -> Value;
                serialize_unit() -> Value;
                serialize_unit_struct(&'static str) -> Value;
                serialize_seq(Option<usize>) -> Self::SerializeSeq;
                serialize_tuple(usize) -> Self::SerializeTuple;
                serialize_tuple_struct(&'static str, usize) -> Self::SerializeTupleStruct;
                serialize_tuple_variant(&'static str, u32, &'static str, usize)
                    -> Self::SerializeTupleVariant;
                serialize_map(Option<usize>) -> Self::SerializeMap;
                serialize_struct_variant(&'static str, u32, &'static str, usize)
                    -> Self::SerializeStructVariant;
            }
        }

        struct Fields(Vec<(&'static str, Value)>);

        impl ser::SerializeStruct for Fields {
            type Ok = Value;
            type Error = Error;

            fn serialize_field<T: Serialize + ?Sized>(
                &mut self,
                key: &'static str,
                value: &T,
            ) -> Result<(), Error> {
                self.0.push((key, value.serialize(ValueSerializer)?));
                Ok(())
            }

            fn end(self) -> Result<Value, Error> {
                Ok(Value::Struct(self.0))
            }
        }

        impl IntoDeserializer<'_, Error> for Value {
            type Deserializer = Self;

            fn into_deserializer(self) -> Self {
                self
            }
        }

        impl<'de> de::Deserializer<'de> for Value {
            type Error = Error;

            fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
                match self {
                    Self::Null => visitor.visit_none(),
                    Self::I64(v) => visitor.visit_i64(v),
                    Self::U64(v) => visitor.visit_u64(v),
                    Self::F32(v) => visitor.visit_f32(v),
                    Self::Str(v) => visitor.visit_string(v),
                    Self::Struct(fields) => {
                        MapDeserializer::new(fields.into_iter()).deserialize_any(visitor)
                    }
                }
            }

            fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
                match self {
                    Self::Null => visitor.visit_none(),
                    other => visitor.visit_some(other),
                }
            }

            fn deserialize_enum<V: Visitor<'de>>(
                self,
                _: &'static str,
                _: &'static [&'static str],
                visitor: V,
            ) -> Result<V::Value, Error> {
                match self {
                    Self::Str(variant) => visitor.visit_enum(variant.into_deserializer()),
                    _ => unsupported("enums that are not strings"),
                }
            }

            forward_to_deserialize_any! {
                bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes
                byte_buf unit unit_struct newtype_struct seq tuple tuple_struct map struct
                identifier ignored_any
            }
        }
    }
}

