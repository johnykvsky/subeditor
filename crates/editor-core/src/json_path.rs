//! File names in JSON: a string, or an array of bytes when the name isn't valid UTF-8.

use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonPath(pub PathBuf);

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Wire {
    Text(String),
    Bytes(Vec<u8>),
}

impl Serialize for JsonPath {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.0.to_str() {
            Some(text) => s.serialize_str(text),
            None => Wire::Bytes(self.0.as_os_str().as_encoded_bytes().to_vec()).serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for JsonPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(match Wire::deserialize(d)? {
            Wire::Text(text) => text.into(),
            #[cfg(unix)]
            Wire::Bytes(b) => {
                use std::os::unix::ffi::OsStringExt;
                std::ffi::OsString::from_vec(b).into()
            }
            #[cfg(not(unix))]
            Wire::Bytes(_) => return Err(serde::de::Error::custom("unsupported file name")),
        }))
    }
}
