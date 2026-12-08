//! Field types for X's responses that never fail to deserialize.
//!
//! X changes its GraphQL responses without notice: a field goes missing, or
//! comes back as another type. A strict struct would then reject the whole
//! post or page. With these types a field of the wrong type reads as empty
//! (`""`, `0`, `false`, no items), as the parser did when it read the JSON by
//! hand, and only that field is lost.
//!
//! Strings and numbers are read through a small [`Value`]. Objects and arrays,
//! which hold most of a response, are read in place without copying.

use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, SeqAccess, Visitor, value::MapAccessDeserializer},
};
use serde_json::Value;
use std::{collections::BTreeMap, fmt, marker::PhantomData, ops::Deref};

/// A string, or `""` for anything else.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text(pub String);

impl Text {
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// This text, or `other` when this one is empty.
    pub fn or<'a>(&'a self, other: &'a Text) -> &'a str {
        if self.is_empty() {
            other.as_str()
        } else {
            self.as_str()
        }
    }
}

impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl<'de> Deserialize<'de> for Text {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(deserializer)? {
            Value::String(text) => Text(text),
            _ => Text::default(),
        })
    }
}

/// A count X sends as a number or as text, or 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Count {
    pub value: u64,
    /// X sent a non-negative whole number, not text.
    pub numeric: bool,
}

impl<'de> Deserialize<'de> for Count {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let number = value.as_u64();
        Ok(Count {
            value: number.or_else(|| value.as_str()?.parse().ok()).unwrap_or(0),
            numeric: number.is_some(),
        })
    }
}

/// `true` only for a JSON `true`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Flag(pub bool);

impl<'de> Deserialize<'de> for Flag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Flag(
            Value::deserialize(deserializer)?.as_bool().unwrap_or(false),
        ))
    }
}

/// Whether the field is there with any value but `null`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Present(pub bool);

impl<'de> Deserialize<'de> for Present {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Present(!IsNull::deserialize(deserializer)?.0))
    }
}

/// Reads past any value, noting only whether it was `null`.
struct IsNull(bool);

impl<'de> Deserialize<'de> for IsNull {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Check;
        impl<'de> Visitor<'de> for Check {
            type Value = IsNull;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("any value")
            }
            fn visit_unit<E>(self) -> Result<IsNull, E> {
                Ok(IsNull(true))
            }
            fn visit_none<E>(self) -> Result<IsNull, E> {
                Ok(IsNull(true))
            }
            fn visit_bool<E>(self, _: bool) -> Result<IsNull, E> {
                Ok(IsNull(false))
            }
            fn visit_i64<E>(self, _: i64) -> Result<IsNull, E> {
                Ok(IsNull(false))
            }
            fn visit_u64<E>(self, _: u64) -> Result<IsNull, E> {
                Ok(IsNull(false))
            }
            fn visit_f64<E>(self, _: f64) -> Result<IsNull, E> {
                Ok(IsNull(false))
            }
            fn visit_str<E>(self, _: &str) -> Result<IsNull, E> {
                Ok(IsNull(false))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<IsNull, A::Error> {
                drain_seq(seq)?;
                Ok(IsNull(false))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<IsNull, A::Error> {
                drain_map(map)?;
                Ok(IsNull(false))
            }
        }
        deserializer.deserialize_any(Check)
    }
}

/// Whether the field is an object with at least one key.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Filled(pub bool);

impl<'de> Deserialize<'de> for Filled {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Filled(
            Value::deserialize(deserializer)?
                .as_object()
                .is_some_and(|object| !object.is_empty()),
        ))
    }
}

/// An array kept as JSON values, or no items.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values(pub Vec<Value>);

impl<'de> Deserialize<'de> for Values {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(deserializer)? {
            Value::Array(items) => Values(items),
            _ => Values::default(),
        })
    }
}

/// An object read as `T`, or `T::default()` for anything else. `T`'s fields
/// should all be types from this module, with `#[serde(default)]` on `T`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Obj<T>(pub T);

impl<T> Deref for Obj<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<'de, T: Deserialize<'de> + Default> Deserialize<'de> for Obj<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Object<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de> + Default> Visitor<'de> for Object<T> {
            type Value = Obj<T>;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("any value")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Obj<T>, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Obj)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Obj<T>, A::Error> {
                drain_seq(seq)?;
                Ok(Obj::default())
            }
            other_values!(Obj::default());
        }
        deserializer.deserialize_any(Object(PhantomData))
    }
}

/// An object read as `T`, or nothing for anything else. For types that
/// contain themselves, such as a post that holds its original post, where
/// `T::default()` would never end.
#[derive(Clone, Debug, PartialEq)]
pub struct Nested<T>(pub Option<Box<T>>);

impl<T> Default for Nested<T> {
    fn default() -> Self {
        Nested(None)
    }
}

impl<T> Nested<T> {
    pub fn get(&self) -> Option<&T> {
        self.0.as_deref()
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Nested<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Object<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Object<T> {
            type Value = Nested<T>;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("any value")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Nested<T>, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map))
                    .map(|value| Nested(Some(Box::new(value))))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Nested<T>, A::Error> {
                drain_seq(seq)?;
                Ok(Nested(None))
            }
            other_values!(Nested(None));
        }
        deserializer.deserialize_any(Object(PhantomData))
    }
}

/// An array whose items are read as [`Obj<T>`], or no items.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct List<T>(pub Vec<T>);

impl<T> Deref for List<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.0
    }
}

impl<'de, T: Deserialize<'de> + Default> Deserialize<'de> for List<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Items<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de> + Default> Visitor<'de> for Items<T> {
            type Value = List<T>;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("any value")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<List<T>, A::Error> {
                let mut items = Vec::new();
                while let Some(Obj(item)) = seq.next_element::<Obj<T>>()? {
                    items.push(item);
                }
                Ok(List(items))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<List<T>, A::Error> {
                drain_map(map)?;
                Ok(List::default())
            }
            other_values!(List::default());
        }
        deserializer.deserialize_any(Items(PhantomData))
    }
}

/// An object whose values are read as [`Obj<T>`], by key, or no entries.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dict<T>(pub BTreeMap<String, T>);

impl<'de, T: Deserialize<'de> + Default> Deserialize<'de> for Dict<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Entries<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de> + Default> Visitor<'de> for Entries<T> {
            type Value = Dict<T>;
            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("any value")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Dict<T>, A::Error> {
                let mut entries = BTreeMap::new();
                while let Some((key, Obj(value))) = map.next_entry::<String, Obj<T>>()? {
                    entries.insert(key, value);
                }
                Ok(Dict(entries))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Dict<T>, A::Error> {
                drain_seq(seq)?;
                Ok(Dict::default())
            }
            other_values!(Dict::default());
        }
        deserializer.deserialize_any(Entries(PhantomData))
    }
}

/// Visitor methods that read a string, number, boolean or `null` as `$empty`.
macro_rules! other_values {
    ($empty:expr) => {
        fn visit_unit<E>(self) -> Result<Self::Value, E> {
            Ok($empty)
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> {
            Ok($empty)
        }
        fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
            Ok($empty)
        }
        fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
            Ok($empty)
        }
        fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
            Ok($empty)
        }
        fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
            Ok($empty)
        }
        fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
            Ok($empty)
        }
    };
}
use other_values;

/// Reads past an array: a deserializer may require every item to be read.
fn drain_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<(), A::Error> {
    while seq.next_element::<IgnoredAny>()?.is_some() {}
    Ok(())
}

fn drain_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<(), A::Error> {
    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
    Ok(())
}

/// Reads the object type `T` from a JSON value that may be anything; a
/// value that is not an object gives `T::default()`. For a [`List`] or
/// another type from this module, call its `deserialize` instead.
pub fn read<T: for<'de> Deserialize<'de> + Default>(value: &Value) -> T {
    Obj::<T>::deserialize(value)
        .map(|Obj(value)| value)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(Debug, Default, Deserialize, PartialEq)]
    #[serde(default)]
    struct Sample {
        text: Text,
        count: Count,
        flag: Flag,
        present: Present,
        filled: Filled,
        values: Values,
        inner: Obj<Inner>,
        items: List<Inner>,
        named: Dict<Inner>,
    }

    #[derive(Debug, Default, Deserialize, PartialEq)]
    #[serde(default)]
    struct Inner {
        name: Text,
    }

    #[test]
    fn values_of_the_expected_type_are_read() {
        let sample: Sample = read(&json!({
            "text": "a", "count": 3, "flag": true, "present": 0, "filled": {"k": 1},
            "values": [1, "x"], "inner": {"name": "n"}, "items": [{"name": "i"}],
            "named": {"large": {"name": "l"}}, "unknown": [1, 2]
        }));
        assert_eq!(sample.text, "a");
        assert_eq!(
            sample.count,
            Count {
                value: 3,
                numeric: true
            }
        );
        assert!(sample.flag.0 && sample.present.0 && sample.filled.0);
        assert_eq!(sample.values.0, [json!(1), json!("x")]);
        assert_eq!(sample.inner.name, "n");
        assert_eq!(sample.items[0].name, "i");
        assert_eq!(sample.named.0["large"].name, "l");
    }

    #[test]
    fn counts_also_read_text_and_nothing_else() {
        let count = |value| read::<Sample>(&json!({ "count": value })).count;
        assert_eq!(
            count(json!("12")),
            Count {
                value: 12,
                numeric: false
            }
        );
        assert_eq!(count(json!(-5)), Count::default());
        assert_eq!(count(json!(1.5)), Count::default());
        assert_eq!(count(json!("many")), Count::default());
        assert_eq!(count(json!({"n": 1})), Count::default());
    }

    #[test]
    fn values_of_another_type_read_as_empty_without_losing_the_rest() {
        for wrong in [
            json!(null),
            json!(7),
            json!("s"),
            json!(true),
            json!([1, {"name": "x"}]),
            json!({"a": [1]}),
        ] {
            let sample: Sample = read(&json!({
                "text": wrong, "count": wrong, "flag": wrong, "filled": wrong, "values": wrong,
                "inner": wrong, "items": wrong, "named": wrong, "kept": 1, "present": wrong
            }));
            let present = !wrong.is_null();
            let mut expected = Sample {
                present: Present(present),
                ..Sample::default()
            };
            if let Some(object) = wrong.as_object() {
                expected.filled = Filled(!object.is_empty());
                expected.named = Dict([("a".to_owned(), Inner::default())].into());
            }
            if let Some(items) = wrong.as_array() {
                expected.values = Values(items.clone());
                expected.items = List(vec![
                    Inner::default(),
                    Inner {
                        name: Text("x".into()),
                    },
                ]);
            }
            if wrong.as_bool() == Some(true) {
                expected.flag = Flag(true);
            }
            if wrong.is_string() {
                expected.text = Text("s".into());
            }
            if wrong.as_u64() == Some(7) {
                expected.count = Count {
                    value: 7,
                    numeric: true,
                };
            }
            assert_eq!(sample, expected, "{wrong}");
        }
        assert_eq!(read::<Sample>(&json!("not an object")), Sample::default());
    }
}
