//! The query of a request, read into structs. A parameter that none of them has is refused: an agent that
//! asks for `?status=done` would take every card for a done one.

use axum::extract::{FromRequestParts, Query};
use axum::http::Uri;
use axum::http::request::Parts;
use serde::de::{DeserializeOwned, Deserializer, Error as _, Visitor, value};
use serde::forward_to_deserialize_any;

use super::{ApiError, ApiResult};
use crate::{App, Error};

/// The longest name of a parameter that is told back.
const NAME_MAX: usize = 64;

/// What a handler reads from the query: a tuple of structs, or nothing. One struct each for a filter and for
/// `PageRequest`, rather than `#[serde(flatten)]`, which cannot parse numbers from a query.
pub trait Asks: Sized {
    fn of(uri: &Uri) -> ApiResult<Self>;
}

macro_rules! asks {
    ($($name:ident)*) => {
        impl<$($name: DeserializeOwned),*> Asks for ($($name,)*) {
            fn of(uri: &Uri) -> ApiResult<Self> {
                let known: &[&[&'static str]] = &[$(names::<$name>()),*];
                refuse_unknown(uri, &known.concat())?;
                Ok(($(read::<$name>(uri)?,)*))
            }
        }
    };
}

asks!();
asks!(A);
asks!(A B);
asks!(A B C);

/// For a handler without a `Caller`, which reads the query itself.
pub struct Params<Q>(#[allow(dead_code)] pub Q);

impl<Q: Asks> FromRequestParts<App> for Params<Q> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &App) -> ApiResult<Self> {
        Q::of(&parts.uri).map(Self)
    }
}

fn read<T: DeserializeOwned>(uri: &Uri) -> ApiResult<T> {
    match Query::try_from_uri(uri) {
        Ok(Query(value)) => Ok(value),
        Err(rejection) => Err(Error::BadRequest(rejection.body_text()).into()),
    }
}

fn refuse_unknown(uri: &Uri, known: &[&'static str]) -> ApiResult<()> {
    let sent: Vec<(String, String)> = serde_urlencoded::from_str(uri.query().unwrap_or_default())
        .map_err(|error| Error::BadRequest(error.to_string()))?;
    match sent
        .iter()
        .find(|(name, _)| !known.contains(&name.as_str()))
    {
        None => Ok(()),
        Some((name, _)) => Err(Error::UnknownParameter {
            name: name.chars().take(NAME_MAX).collect(),
            known: known.to_vec(),
        }
        .into()),
    }
}

/// The names of a struct's fields, as they are sent: what its `Deserialize` asks of a format.
fn names<T: DeserializeOwned>() -> &'static [&'static str] {
    let mut names: &'static [&'static str] = &[];
    // Always an error, once it said them.
    let _ = T::deserialize(Fields(&mut names));
    names
}

struct Fields<'a>(&'a mut &'static [&'static str]);

impl<'de> Deserializer<'de> for Fields<'_> {
    type Error = value::Error;

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Self::Error> {
        *self.0 = fields;
        Err(value::Error::custom("only the names were asked for"))
    }

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
        Err(value::Error::custom("not a struct with fields"))
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
        unit_struct newtype_struct seq tuple tuple_struct map enum identifier ignored_any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::PageRequest;

    #[test]
    fn says_which_parameter_is_unknown_and_which_there_are() {
        let of = |query: &str| {
            let uri: Uri = format!("/x?{query}").parse().unwrap();
            <(PageRequest,)>::of(&uri).map_err(|ApiError(error)| error.to_string())
        };
        assert_eq!(of("limit=3&").unwrap().0.limit, Some(3));
        assert_eq!(
            of("limit=3&status=done").unwrap_err(),
            "there is no parameter `status` here: there are `limit`, `cursor`"
        );
        assert!(of(&"n".repeat(999)).unwrap_err().len() < 200);
        let none = <()>::of(&"/x?limit=3".parse().unwrap()).unwrap_err();
        assert_eq!(
            none.0.to_string(),
            "there is no parameter `limit` here: this request takes none"
        );
    }
}
