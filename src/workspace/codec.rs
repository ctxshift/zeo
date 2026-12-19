//! Compact binary serialization and zero-allocation streaming SHA-256 digests.
//!
//! Used exclusively by Zeo's persistent compiler caches to replace heavyweight
//! textual JSON serialization and hashing without introducing external crates.

use serde::de::{self, Deserialize, DeserializeSeed, IntoDeserializer};
use serde::ser::{self, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Error(String);

impl Error {
    fn custom(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl ser::Error for Error {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self(msg.to_string())
    }
}

impl de::Error for Error {
    fn custom<T: fmt::Display>(msg: T) -> Self {
        Self(msg.to_string())
    }
}

impl From<Error> for String {
    fn from(error: Error) -> Self {
        error.0
    }
}

pub(crate) fn to_vec<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    value.serialize(&mut Encoder {
        sink: &mut out,
        locations: LocationPolicy::Exact,
    })?;
    Ok(out)
}

pub(crate) fn from_slice<'de, T: Deserialize<'de>>(bytes: &'de [u8]) -> Result<T, Error> {
    let mut decoder = Decoder { remaining: bytes };
    let value = T::deserialize(&mut decoder)?;
    if !decoder.remaining.is_empty() {
        return Err(Error::custom(format!(
            "unexpected {} trailing bytes in binary payload",
            decoder.remaining.len()
        )));
    }
    Ok(value)
}

pub(crate) fn digest<T: Serialize + ?Sized>(value: &T) -> Result<String, Error> {
    let mut hasher = Hasher::new();
    hasher.feed(value)?;
    Ok(hasher.finish())
}

pub(crate) fn digest_strip_locations<T: Serialize + ?Sized>(value: &T) -> Result<String, Error> {
    let mut hasher = Hasher::new();
    hasher.feed_strip_locations(value)?;
    Ok(hasher.finish())
}

pub(crate) fn digest_relative_tokens<T: Serialize + ?Sized>(
    value: &T,
    base_offset: usize,
) -> Result<String, Error> {
    let mut hasher = Hasher::new();
    value.serialize(&mut Encoder {
        sink: &mut hasher.0,
        locations: LocationPolicy::RelativeTokens(base_offset),
    })?;
    Ok(hasher.finish())
}

pub(crate) struct Hasher(Sha256);

impl Hasher {
    pub(crate) fn new() -> Self {
        Self(Sha256::new())
    }

    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    pub(crate) fn feed<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut Encoder {
            sink: &mut self.0,
            locations: LocationPolicy::Exact,
        })
    }

    pub(crate) fn feed_strip_locations<T: Serialize + ?Sized>(
        &mut self,
        value: &T,
    ) -> Result<(), Error> {
        value.serialize(&mut Encoder {
            sink: &mut self.0,
            locations: LocationPolicy::StripLocations,
        })
    }

    pub(crate) fn finish(self) -> String {
        crate::fingerprint::hex(&self.0.finalize())
    }
}

trait Sink {
    fn write_all(&mut self, bytes: &[u8]);
}

impl Sink for Vec<u8> {
    fn write_all(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

impl Sink for Sha256 {
    fn write_all(&mut self, bytes: &[u8]) {
        self.update(bytes);
    }
}

#[derive(Clone, Copy)]
enum LocationPolicy {
    Exact,
    StripLocations,
    RelativeTokens(usize),
}

struct Encoder<'a> {
    sink: &'a mut dyn Sink,
    locations: LocationPolicy,
}

impl Encoder<'_> {
    fn write_byte(&mut self, byte: u8) {
        self.sink.write_all(&[byte]);
    }

    fn write_varint_u64(&mut self, mut value: u64) {
        loop {
            let low = value.to_le_bytes()[0] & 0x7f;
            value >>= 7;
            if value == 0 {
                self.write_byte(low);
                return;
            }
            self.write_byte(low | 0x80);
        }
    }

    fn write_varint_u128(&mut self, mut value: u128) {
        loop {
            let low = value.to_le_bytes()[0] & 0x7f;
            value >>= 7;
            if value == 0 {
                self.write_byte(low);
                return;
            }
            self.write_byte(low | 0x80);
        }
    }

    fn write_len(&mut self, len: usize) -> Result<(), Error> {
        let len = u64::try_from(len).map_err(|_| Error::custom("length exceeds u64 range"))?;
        self.write_varint_u64(len);
        Ok(())
    }

    fn start_compound(&mut self, len: Option<usize>) -> Result<CompoundEncoder<'_>, Error> {
        match len {
            Some(len) => {
                self.write_len(len)?;
                Ok(CompoundEncoder::Direct(self.sink, self.locations))
            }
            None => Ok(CompoundEncoder::Buffered {
                parent: self.sink,
                count: 0,
                buffer: Vec::new(),
                locations: self.locations,
            }),
        }
    }
}

enum CompoundEncoder<'a> {
    Direct(&'a mut dyn Sink, LocationPolicy),
    Buffered {
        parent: &'a mut dyn Sink,
        count: usize,
        buffer: Vec<u8>,
        locations: LocationPolicy,
    },
}

impl CompoundEncoder<'_> {
    fn serialize_element_value<T: Serialize + ?Sized>(
        &mut self,
        value: &T,
        count_element: bool,
    ) -> Result<(), Error> {
        match self {
            Self::Direct(sink, locations) => value.serialize(&mut Encoder {
                sink: *sink,
                locations: *locations,
            }),
            Self::Buffered {
                count,
                buffer,
                locations,
                ..
            } => {
                if count_element {
                    *count += 1;
                }
                value.serialize(&mut Encoder {
                    sink: buffer,
                    locations: *locations,
                })
            }
        }
    }

    fn finish(self) -> Result<(), Error> {
        match self {
            Self::Direct(_, _) => Ok(()),
            Self::Buffered {
                parent,
                count,
                buffer,
                locations,
            } => {
                let mut header = Encoder {
                    sink: parent,
                    locations,
                };
                header.write_len(count)?;
                parent.write_all(&buffer);
                Ok(())
            }
        }
    }
}

#[derive(Clone, Copy)]
enum StructLocationMode {
    Normal,
    StripOffsetAndEnd,
    RelativeTokenOffsets(usize),
}

struct StructEncoder<'a, 's> {
    encoder: &'a mut Encoder<'s>,
    mode: StructLocationMode,
}

impl<'a, 's> ser::Serializer for &'a mut Encoder<'s> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = CompoundEncoder<'a>;
    type SerializeTuple = &'a mut Encoder<'s>;
    type SerializeTupleStruct = &'a mut Encoder<'s>;
    type SerializeTupleVariant = &'a mut Encoder<'s>;
    type SerializeMap = CompoundEncoder<'a>;
    type SerializeStruct = StructEncoder<'a, 's>;
    type SerializeStructVariant = &'a mut Encoder<'s>;

    fn serialize_bool(self, v: bool) -> Result<(), Error> {
        self.write_byte(u8::from(v));
        Ok(())
    }

    fn serialize_i8(self, v: i8) -> Result<(), Error> {
        self.sink.write_all(&v.to_le_bytes());
        Ok(())
    }

    fn serialize_i16(self, v: i16) -> Result<(), Error> {
        let encoded = u16::from_le_bytes(((v << 1) ^ (v >> 15)).to_le_bytes());
        self.write_varint_u64(u64::from(encoded));
        Ok(())
    }

    fn serialize_i32(self, v: i32) -> Result<(), Error> {
        let encoded = u32::from_le_bytes(((v << 1) ^ (v >> 31)).to_le_bytes());
        self.write_varint_u64(u64::from(encoded));
        Ok(())
    }

    fn serialize_i64(self, v: i64) -> Result<(), Error> {
        let encoded = u64::from_le_bytes(((v << 1) ^ (v >> 63)).to_le_bytes());
        self.write_varint_u64(encoded);
        Ok(())
    }

    fn serialize_i128(self, v: i128) -> Result<(), Error> {
        let encoded = u128::from_le_bytes(((v << 1) ^ (v >> 127)).to_le_bytes());
        self.write_varint_u128(encoded);
        Ok(())
    }

    fn serialize_u8(self, v: u8) -> Result<(), Error> {
        self.write_byte(v);
        Ok(())
    }

    fn serialize_u16(self, v: u16) -> Result<(), Error> {
        self.write_varint_u64(u64::from(v));
        Ok(())
    }

    fn serialize_u32(self, v: u32) -> Result<(), Error> {
        self.write_varint_u64(u64::from(v));
        Ok(())
    }

    fn serialize_u64(self, v: u64) -> Result<(), Error> {
        self.write_varint_u64(v);
        Ok(())
    }

    fn serialize_u128(self, v: u128) -> Result<(), Error> {
        self.write_varint_u128(v);
        Ok(())
    }

    fn serialize_f32(self, v: f32) -> Result<(), Error> {
        self.sink.write_all(&v.to_le_bytes());
        Ok(())
    }

    fn serialize_f64(self, v: f64) -> Result<(), Error> {
        self.sink.write_all(&v.to_le_bytes());
        Ok(())
    }

    fn serialize_char(self, v: char) -> Result<(), Error> {
        self.write_varint_u64(u64::from(u32::from(v)));
        Ok(())
    }

    fn serialize_str(self, v: &str) -> Result<(), Error> {
        self.serialize_bytes(v.as_bytes())
    }

    fn serialize_bytes(self, v: &[u8]) -> Result<(), Error> {
        self.write_len(v.len())?;
        self.sink.write_all(v);
        Ok(())
    }

    fn serialize_none(self) -> Result<(), Error> {
        self.write_byte(0);
        Ok(())
    }

    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Error> {
        self.write_byte(1);
        value.serialize(self)
    }

    fn serialize_unit(self) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
        Ok(())
    }

    fn serialize_unit_variant(
        self,
        _name: &'static str,
        variant_index: u32,
        _variant: &'static str,
    ) -> Result<(), Error> {
        self.write_varint_u64(u64::from(variant_index));
        Ok(())
    }

    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        value.serialize(self)
    }

    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        variant_index: u32,
        _variant: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.write_varint_u64(u64::from(variant_index));
        value.serialize(self)
    }

    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        self.start_compound(len)
    }

    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Error> {
        Ok(self)
    }

    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, Error> {
        Ok(self)
    }

    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        self.write_varint_u64(u64::from(variant_index));
        Ok(self)
    }

    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, Error> {
        self.start_compound(len)
    }

    fn serialize_struct(
        self,
        name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Error> {
        let mode = match (self.locations, name) {
            (LocationPolicy::StripLocations, "Token" | "NamedTest" | "Static" | "Function") => {
                StructLocationMode::StripOffsetAndEnd
            }
            (LocationPolicy::RelativeTokens(base), "Token") => {
                StructLocationMode::RelativeTokenOffsets(base)
            }
            _ => StructLocationMode::Normal,
        };
        Ok(StructEncoder {
            encoder: self,
            mode,
        })
    }

    fn serialize_struct_variant(
        self,
        _name: &'static str,
        variant_index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        self.write_varint_u64(u64::from(variant_index));
        Ok(self)
    }
}

impl ser::SerializeSeq for CompoundEncoder<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.serialize_element_value(value, true)
    }

    fn end(self) -> Result<(), Error> {
        self.finish()
    }
}

impl ser::SerializeMap for CompoundEncoder<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        self.serialize_element_value(key, false)
    }

    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.serialize_element_value(value, true)
    }

    fn end(self) -> Result<(), Error> {
        self.finish()
    }
}

impl ser::SerializeTuple for &mut Encoder<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeTupleStruct for &mut Encoder<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeTupleVariant for &mut Encoder<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        value.serialize(&mut **self)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

impl ser::SerializeStruct for StructEncoder<'_, '_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        match self.mode {
            StructLocationMode::StripOffsetAndEnd if matches!(key, "offset" | "end") => Ok(()),
            StructLocationMode::RelativeTokenOffsets(base) if matches!(key, "offset" | "end") => {
                value.serialize(RelativeOffsetSerializer {
                    encoder: &mut *self.encoder,
                    base,
                })
            }
            _ => value.serialize(&mut *self.encoder),
        }
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

struct RelativeOffsetSerializer<'a, 's> {
    encoder: &'a mut Encoder<'s>,
    base: usize,
}

impl RelativeOffsetSerializer<'_, '_> {
    fn encode_offset(self, raw: u64) -> Result<(), Error> {
        use ser::Serializer as _;
        let base = u64::try_from(self.base)
            .map_err(|_| Error::custom("base token offset exceeds u64 range"))?;
        self.encoder
            .serialize_i128(i128::from(raw) - i128::from(base))
    }

    fn wrong_type() -> Error {
        Error::custom("token location field must serialize as an unsigned integer")
    }
}

impl ser::Serializer for RelativeOffsetSerializer<'_, '_> {
    type Ok = ();
    type Error = Error;
    type SerializeSeq = ser::Impossible<(), Error>;
    type SerializeTuple = ser::Impossible<(), Error>;
    type SerializeTupleStruct = ser::Impossible<(), Error>;
    type SerializeTupleVariant = ser::Impossible<(), Error>;
    type SerializeMap = ser::Impossible<(), Error>;
    type SerializeStruct = ser::Impossible<(), Error>;
    type SerializeStructVariant = ser::Impossible<(), Error>;

    fn serialize_bool(self, _v: bool) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_i8(self, _v: i8) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_i16(self, _v: i16) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_i32(self, _v: i32) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_i64(self, _v: i64) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_u8(self, v: u8) -> Result<(), Error> {
        self.encode_offset(u64::from(v))
    }
    fn serialize_u16(self, v: u16) -> Result<(), Error> {
        self.encode_offset(u64::from(v))
    }
    fn serialize_u32(self, v: u32) -> Result<(), Error> {
        self.encode_offset(u64::from(v))
    }
    fn serialize_u64(self, v: u64) -> Result<(), Error> {
        self.encode_offset(v)
    }
    fn serialize_f32(self, _v: f32) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_f64(self, _v: f64) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_char(self, _v: char) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_str(self, _v: &str) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_bytes(self, _v: &[u8]) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_none(self) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, _v: &T) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_unit(self) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _idx: u32,
        _variant: &'static str,
    ) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _v: &T,
    ) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _idx: u32,
        _variant: &'static str,
        _v: &T,
    ) -> Result<(), Error> {
        Err(Self::wrong_type())
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Error> {
        Err(Self::wrong_type())
    }
    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Error> {
        Err(Self::wrong_type())
    }
    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, Error> {
        Err(Self::wrong_type())
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _idx: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Error> {
        Err(Self::wrong_type())
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Error> {
        Err(Self::wrong_type())
    }
    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Error> {
        Err(Self::wrong_type())
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _idx: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Error> {
        Err(Self::wrong_type())
    }
}

impl ser::SerializeStructVariant for &mut Encoder<'_> {
    type Ok = ();
    type Error = Error;

    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        _key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        value.serialize(&mut **self)
    }

    fn end(self) -> Result<(), Error> {
        Ok(())
    }
}

struct Decoder<'de> {
    remaining: &'de [u8],
}

impl<'de> Decoder<'de> {
    fn read_byte(&mut self) -> Result<u8, Error> {
        let Some((&head, tail)) = self.remaining.split_first() else {
            return Err(Error::custom("unexpected end of binary cache payload"));
        };
        self.remaining = tail;
        Ok(head)
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'de [u8], Error> {
        if len > self.remaining.len() {
            return Err(Error::custom(format!(
                "binary cache payload truncated: wanted {len} bytes with {} remaining",
                self.remaining.len()
            )));
        }
        let (head, tail) = self.remaining.split_at(len);
        self.remaining = tail;
        Ok(head)
    }

    fn read_array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.read_bytes(N)?
            .try_into()
            .map_err(|_| Error::custom("slice length mismatch"))
    }

    fn read_varint_u64(&mut self) -> Result<u64, Error> {
        let mut out = 0u64;
        let mut shift = 0u32;
        loop {
            let byte = self.read_byte()?;
            if shift == 63 && byte > 1 {
                return Err(Error::custom("u64 varint overflow"));
            }
            out |= u64::from(byte & 0x7f) << shift;
            if (byte & 0x80) == 0 {
                return Ok(out);
            }
            shift += 7;
        }
    }

    fn read_varint_u128(&mut self) -> Result<u128, Error> {
        let mut out = 0u128;
        let mut shift = 0u32;
        loop {
            let byte = self.read_byte()?;
            if shift == 126 && byte > 3 {
                return Err(Error::custom("u128 varint overflow"));
            }
            out |= u128::from(byte & 0x7f) << shift;
            if (byte & 0x80) == 0 {
                return Ok(out);
            }
            shift += 7;
        }
    }

    fn read_len(&mut self) -> Result<usize, Error> {
        let raw = self.read_varint_u64()?;
        usize::try_from(raw).map_err(|_| Error::custom("binary length exceeds usize range"))
    }

    fn capped_hint(&self, count: usize) -> usize {
        // Guard against corrupted headers asking containers to preallocate gigabytes.
        count.min(self.remaining.len()).min(1024)
    }
}

impl<'de> de::Deserializer<'de> for &mut Decoder<'de> {
    type Error = Error;

    fn deserialize_any<V: de::Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
        Err(Error::custom(
            "compact binary codec requires typed deserialization",
        ))
    }

    fn deserialize_bool<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.read_byte()? {
            0 => visitor.visit_bool(false),
            1 => visitor.visit_bool(true),
            other => Err(Error::custom(format!("invalid boolean tag {other}"))),
        }
    }

    fn deserialize_i8<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_i8(i8::from_le_bytes(self.read_array::<1>()?))
    }

    fn deserialize_i16<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let raw = u16::try_from(self.read_varint_u64()?)
            .map_err(|_| Error::custom("i16 varint out of range"))?;
        let half = i16::from_le_bytes((raw >> 1).to_le_bytes());
        let mask = i16::from_le_bytes((raw & 1).to_le_bytes());
        visitor.visit_i16(half ^ -mask)
    }

    fn deserialize_i32<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let raw = u32::try_from(self.read_varint_u64()?)
            .map_err(|_| Error::custom("i32 varint out of range"))?;
        let half = i32::from_le_bytes((raw >> 1).to_le_bytes());
        let mask = i32::from_le_bytes((raw & 1).to_le_bytes());
        visitor.visit_i32(half ^ -mask)
    }

    fn deserialize_i64<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let raw = self.read_varint_u64()?;
        let half = i64::from_le_bytes((raw >> 1).to_le_bytes());
        let mask = i64::from_le_bytes((raw & 1).to_le_bytes());
        visitor.visit_i64(half ^ -mask)
    }

    fn deserialize_i128<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let raw = self.read_varint_u128()?;
        let half = i128::from_le_bytes((raw >> 1).to_le_bytes());
        let mask = i128::from_le_bytes((raw & 1).to_le_bytes());
        visitor.visit_i128(half ^ -mask)
    }

    fn deserialize_u8<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_u8(self.read_byte()?)
    }

    fn deserialize_u16<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let raw = u16::try_from(self.read_varint_u64()?)
            .map_err(|_| Error::custom("u16 varint out of range"))?;
        visitor.visit_u16(raw)
    }

    fn deserialize_u32<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let raw = u32::try_from(self.read_varint_u64()?)
            .map_err(|_| Error::custom("u32 varint out of range"))?;
        visitor.visit_u32(raw)
    }

    fn deserialize_u64<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_u64(self.read_varint_u64()?)
    }

    fn deserialize_u128<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_u128(self.read_varint_u128()?)
    }

    fn deserialize_f32<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_f32(f32::from_le_bytes(self.read_array::<4>()?))
    }

    fn deserialize_f64<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_f64(f64::from_le_bytes(self.read_array::<8>()?))
    }

    fn deserialize_char<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let code = u32::try_from(self.read_varint_u64()?)
            .map_err(|_| Error::custom("char scalar out of u32 range"))?;
        let ch = char::from_u32(code)
            .ok_or_else(|| Error::custom(format!("invalid char scalar {code}")))?;
        visitor.visit_char(ch)
    }

    fn deserialize_str<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let len = self.read_len()?;
        let bytes = self.read_bytes(len)?;
        let text = std::str::from_utf8(bytes)
            .map_err(|err| Error::custom(format!("invalid utf-8 in binary cache: {err}")))?;
        visitor.visit_borrowed_str(text)
    }

    fn deserialize_string<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_str(visitor)
    }

    fn deserialize_bytes<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let len = self.read_len()?;
        visitor.visit_borrowed_bytes(self.read_bytes(len)?)
    }

    fn deserialize_byte_buf<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_bytes(visitor)
    }

    fn deserialize_option<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        match self.read_byte()? {
            0 => visitor.visit_none(),
            1 => visitor.visit_some(self),
            other => Err(Error::custom(format!("invalid option tag {other}"))),
        }
    }

    fn deserialize_unit<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        visitor.visit_unit()
    }

    fn deserialize_unit_struct<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_unit()
    }

    fn deserialize_newtype_struct<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_seq<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let remaining = self.read_len()?;
        visitor.visit_seq(FixedSeqDecoder {
            decoder: self,
            remaining,
        })
    }

    fn deserialize_tuple<V: de::Visitor<'de>>(
        self,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_seq(FixedSeqDecoder {
            decoder: self,
            remaining: len,
        })
    }

    fn deserialize_tuple_struct<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        len: usize,
        visitor: V,
    ) -> Result<V::Value, Error> {
        self.deserialize_tuple(len, visitor)
    }

    fn deserialize_map<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        let remaining = self.read_len()?;
        visitor.visit_map(FixedSeqDecoder {
            decoder: self,
            remaining,
        })
    }

    fn deserialize_struct<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        self.deserialize_tuple(fields.len(), visitor)
    }

    fn deserialize_enum<V: de::Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        visitor.visit_enum(self)
    }

    fn deserialize_identifier<V: de::Visitor<'de>>(self, visitor: V) -> Result<V::Value, Error> {
        self.deserialize_u32(visitor)
    }

    fn deserialize_ignored_any<V: de::Visitor<'de>>(self, _visitor: V) -> Result<V::Value, Error> {
        Err(Error::custom(
            "compact binary codec does not support ignored arbitrary fields",
        ))
    }
}

struct FixedSeqDecoder<'a, 'de> {
    decoder: &'a mut Decoder<'de>,
    remaining: usize,
}

impl<'de> de::SeqAccess<'de> for FixedSeqDecoder<'_, 'de> {
    type Error = Error;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, Error> {
        if self.remaining == 0 {
            return Ok(None);
        }
        self.remaining -= 1;
        seed.deserialize(&mut *self.decoder).map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.decoder.capped_hint(self.remaining))
    }
}

impl<'de> de::MapAccess<'de> for FixedSeqDecoder<'_, 'de> {
    type Error = Error;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, Error> {
        if self.remaining == 0 {
            return Ok(None);
        }
        self.remaining -= 1;
        seed.deserialize(&mut *self.decoder).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, Error> {
        seed.deserialize(&mut *self.decoder)
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.decoder.capped_hint(self.remaining))
    }
}

impl<'de> de::EnumAccess<'de> for &mut Decoder<'de> {
    type Error = Error;
    type Variant = Self;

    fn variant_seed<V: DeserializeSeed<'de>>(self, seed: V) -> Result<(V::Value, Self), Error> {
        let index = u32::try_from(self.read_varint_u64()?)
            .map_err(|_| Error::custom("enum variant index out of u32 range"))?;
        let value = seed.deserialize(index.into_deserializer())?;
        Ok((value, self))
    }
}

impl<'de> de::VariantAccess<'de> for &mut Decoder<'de> {
    type Error = Error;

    fn unit_variant(self) -> Result<(), Error> {
        Ok(())
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, Error> {
        seed.deserialize(self)
    }

    fn tuple_variant<V: de::Visitor<'de>>(self, len: usize, visitor: V) -> Result<V::Value, Error> {
        de::Deserializer::deserialize_tuple(self, len, visitor)
    }

    fn struct_variant<V: de::Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, Error> {
        de::Deserializer::deserialize_struct(self, "", fields, visitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arithmetic::integer::Integer;
    use crate::check::{
        DispatchBinding, ExitCleanup, Expression, ExpressionKind, Function, Program, Statement,
        Type,
    };
    use serde::{Deserialize, Serialize};
    use std::collections::{BTreeMap, HashMap};

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    enum SampleEnum {
        Unit,
        Newtype(String),
        Tuple(i64, bool),
        Struct { a: u128, b: Option<f64> },
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct SampleStruct {
        flag: bool,
        tiny: i8,
        small: i16,
        medium: i32,
        large: i64,
        huge: i128,
        u1: u8,
        u2: u16,
        u3: u32,
        u4: u64,
        u5: u128,
        ch: char,
        float32: f32,
        float64: f64,
        text: String,
        #[serde(with = "serde_bytes_helper")]
        bytes: Vec<u8>,
        map: BTreeMap<String, i32>,
        variants: Vec<SampleEnum>,
        #[serde(skip)]
        skipped: usize,
    }

    mod serde_bytes_helper {
        use serde::{Deserializer, Serializer};

        pub(super) fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
            s.serialize_bytes(bytes)
        }

        pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
            struct BytesVisitor;
            impl serde::de::Visitor<'_> for BytesVisitor {
                type Value = Vec<u8>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("byte buffer")
                }
                fn visit_bytes<E: serde::de::Error>(self, v: &[u8]) -> Result<Vec<u8>, E> {
                    Ok(v.to_vec())
                }
            }
            d.deserialize_byte_buf(BytesVisitor)
        }
    }

    #[test]
    fn round_trips_primitives_collections_enums_and_skipped_fields() {
        let mut map = BTreeMap::new();
        map.insert("alpha".into(), -42);
        map.insert("beta".into(), i32::MIN);
        map.insert("gamma".into(), i32::MAX);
        let original = SampleStruct {
            flag: true,
            tiny: i8::MIN,
            small: i16::MIN,
            medium: i32::MAX,
            large: i64::MIN,
            huge: i128::MIN,
            u1: u8::MAX,
            u2: u16::MAX,
            u3: u32::MAX,
            u4: u64::MAX,
            u5: u128::MAX,
            ch: 'λ',
            float32: 12.25,
            float64: -98765.4321,
            text: "zeo-binary-cache".into(),
            bytes: vec![0, 1, 127, 128, 255],
            map,
            variants: vec![
                SampleEnum::Unit,
                SampleEnum::Newtype("payload".into()),
                SampleEnum::Tuple(-1, false),
                SampleEnum::Struct {
                    a: u128::MAX,
                    b: Some(0.5),
                },
                SampleEnum::Struct { a: 0, b: None },
            ],
            skipped: 99,
        };

        let encoded = to_vec(&original).unwrap();
        let decoded: SampleStruct = from_slice(&encoded).unwrap();
        let mut expected = original.clone();
        expected.skipped = 0;
        assert_eq!(decoded, expected);

        let stream_digest = digest(&original).unwrap();
        let bytes_digest = crate::fingerprint::bytes(&encoded);
        assert_eq!(stream_digest, bytes_digest);
    }

    #[test]
    fn handles_unsized_sequences_and_rejects_corrupted_inputs() {
        struct UnsizedSeq<'a>(&'a [u32]);
        impl Serialize for UnsizedSeq<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                use serde::ser::SerializeSeq;
                let mut seq = serializer.serialize_seq(None)?;
                for item in self.0 {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
        }

        let bytes = to_vec(&UnsizedSeq(&[3, 14, 159, 2653])).unwrap();
        let decoded: Vec<u32> = from_slice(&bytes).unwrap();
        assert_eq!(decoded, vec![3, 14, 159, 2653]);

        // Trailing bytes are rejected.
        let mut with_trailing = bytes.clone();
        with_trailing.push(0);
        assert!(from_slice::<Vec<u32>>(&with_trailing).is_err());

        // Truncated buffer is rejected cleanly.
        assert!(from_slice::<Vec<u32>>(&bytes[..bytes.len() - 1]).is_err());

        // Huge bogus length header is rejected without OOM panic.
        let bogus_len = to_vec(&u64::MAX).unwrap();
        assert!(from_slice::<Vec<u8>>(&bogus_len).is_err());
        assert!(from_slice::<String>(&bogus_len).is_err());
    }

    #[test]
    fn round_trips_checked_ir_program_and_parsed_unit() {
        let mut dispatch_bindings = HashMap::new();
        dispatch_bindings.insert(
            (0, 0),
            DispatchBinding {
                method: "impl_fn".into(),
                receiver: true,
                operator: None,
            },
        );
        let program = Program {
            statics: vec![],
            types: crate::aggregate::Types::default(),
            functions: vec![Function {
                portable: false,
                inline: true,
                transfer: false,
                task: None,
                boundary: None,
                offset: 12,
                symbol: "main".into(),
                file: 0,
                private: false,
                public: true,
                specialization: false,
                generated: false,
                parameters: vec![(0, Type::I32)],
                result: Type::Integer(Integer {
                    signed: true,
                    bits: 32,
                    index: false,
                }),
                contracts: vec![crate::check::Contract {
                    kind: crate::check::ContractKind::Ensures,
                    offset: 24,
                    predicate: crate::check::ContractExpression::Boolean(true),
                }],
                body: vec![Statement::Return {
                    value: Some(Expression {
                        source_offset: None,
                        kind: ExpressionKind::Reference(
                            Box::new(Expression {
                                source_offset: None,
                                kind: ExpressionKind::Local(0),
                                ty: Type::I32,
                            }),
                            7,
                        ),
                        ty: Type::I32,
                    }),
                    cleanup: ExitCleanup::default(),
                    mode: crate::check::ReturnMode::Ordinary,
                }],
            }],
            main: Some(0),
            test_cases: vec![],
            dispatch_bindings,
        };

        let encoded = to_vec(&program).unwrap();
        let decoded: Program = from_slice(&encoded).unwrap();
        assert_eq!(decoded.functions.len(), 1);
        assert_eq!(decoded.functions[0].symbol, "main");
        assert!(decoded.functions[0].inline);
        assert!(matches!(
            decoded.functions[0].contracts.as_slice(),
            [crate::check::Contract {
                kind: crate::check::ContractKind::Ensures,
                offset: 24,
                predicate: crate::check::ContractExpression::Boolean(true),
            }]
        ));
        assert!(decoded.dispatch_bindings.is_empty());
        assert_eq!(
            digest(&program).unwrap(),
            crate::fingerprint::bytes(&encoded)
        );

        let (unit, errors) = crate::syntax::parse_recover(
            "pub fn main(x: i32) -> i32 ensures(result == x + 1) { return x + 1; }",
        );
        assert!(errors.is_empty());
        let unit_bytes = to_vec(&unit).unwrap();
        let decoded_unit: crate::syntax::Unit = from_slice(&unit_bytes).unwrap();
        assert_eq!(decoded_unit.functions.len(), 1);
        assert_eq!(decoded_unit.functions[0].name.text, "main");
        assert_eq!(
            decoded_unit.functions[0].contracts[0].keyword.text,
            "ensures"
        );
        assert_eq!(
            digest(&unit).unwrap(),
            crate::fingerprint::bytes(&unit_bytes)
        );
    }

    #[test]
    fn location_aware_hashing_handles_shifts_and_for_loops() {
        let base = "fn sum(n: i32) -> i32 { for i in 0..10 { } return n; }";
        let shifted = format!("{}{base}", "                    ");
        let space_changed = "fn sum(n: i32) -> i32 { for i in 0..10 {  } return n; }";
        let loop_changed = "fn sum(n: i32) -> i32 { for i in 0..11 { } return n; }";

        let (u_base, e1) = crate::syntax::parse_recover(base);
        let (u_shifted, e2) = crate::syntax::parse_recover(&shifted);
        let (u_space, e3) = crate::syntax::parse_recover(space_changed);
        let (u_loop, e4) = crate::syntax::parse_recover(loop_changed);
        assert!(e1.is_empty() && e2.is_empty() && e3.is_empty() && e4.is_empty());

        let f_base = &u_base.functions[0];
        let f_shifted = &u_shifted.functions[0];
        let f_space = &u_space.functions[0];
        let f_loop = &u_loop.functions[0];

        assert_eq!(
            digest_relative_tokens(f_base, f_base.name.offset).unwrap(),
            digest_relative_tokens(f_shifted, f_shifted.name.offset).unwrap()
        );
        assert_ne!(
            digest_relative_tokens(f_base, f_base.name.offset).unwrap(),
            digest_relative_tokens(f_space, f_space.name.offset).unwrap()
        );
        assert_ne!(
            digest_relative_tokens(f_base, f_base.name.offset).unwrap(),
            digest_relative_tokens(f_loop, f_loop.name.offset).unwrap()
        );

        assert_eq!(
            digest_strip_locations(f_base).unwrap(),
            digest_strip_locations(f_shifted).unwrap()
        );
        assert_eq!(
            digest_strip_locations(f_base).unwrap(),
            digest_strip_locations(f_space).unwrap()
        );
        assert_ne!(
            digest_strip_locations(f_base).unwrap(),
            digest_strip_locations(f_loop).unwrap()
        );
    }
}
