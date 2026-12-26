//! Lists of numbers that cross to another worker as their bytes, in one piece: one by one those of a
//! large mesh hold the window up. (Both sides are of the same build, so of the same byte order.)

use std::fmt;
use std::marker::PhantomData;

use serde::de::{Error, Visitor};
use serde::{Deserializer, Serializer};

pub(crate) fn serialize<T: bytemuck::Pod, S: Serializer>(
    items: &[T],
    to: S,
) -> Result<S::Ok, S::Error> {
    to.serialize_bytes(bytemuck::cast_slice(items))
}

pub(crate) fn deserialize<'de, T: bytemuck::Pod, D: Deserializer<'de>>(
    from: D,
) -> Result<Vec<T>, D::Error> {
    struct Whole<T>(PhantomData<T>);
    impl<T: bytemuck::Pod> Visitor<'_> for Whole<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("the bytes of a list")
        }
        fn visit_bytes<E: Error>(self, bytes: &[u8]) -> Result<Vec<T>, E> {
            if !bytes.len().is_multiple_of(size_of::<T>()) {
                return Err(E::invalid_length(bytes.len(), &self));
            }
            // (they begin anywhere in the message)
            Ok(bytemuck::pod_collect_to_vec(bytes))
        }
    }
    from.deserialize_bytes(Whole(PhantomData))
}

#[cfg(test)]
mod tests {
    use serde::de::IntoDeserializer;
    use serde::de::value::{BytesDeserializer, Error as Plain};

    fn read(bytes: &[u8]) -> Result<Vec<[u32; 3]>, Plain> {
        let bytes: BytesDeserializer<'_, Plain> = bytes.into_deserializer();
        super::deserialize(bytes)
    }

    #[test]
    fn a_list_is_read_from_bytes_that_begin_anywhere() {
        let items = [[1u32, 2, 3], [4, 5, 6]];
        let mut message = vec![9u8];
        message.extend_from_slice(bytemuck::cast_slice(&items));
        assert_eq!(read(&message[1..]).unwrap(), items);
        assert_eq!(read(&[]).unwrap(), [[0u32; 3]; 0]);
        assert!(read(&message).is_err(), "no whole number of items");
    }
}
