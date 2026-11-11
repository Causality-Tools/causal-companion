//! A seal over a record the person approved as a whole, such as a scheduled task (S114): HMAC-SHA256 under
//! the keychain's approval key over the record in canonical JSON, so a changed field, another order of an
//! object's keys making no difference, or another computer's key leaves it unsealed. The record's owner
//! decides what the record holds; nothing here reads a clock or a file.

use hmac::Mac;
use serde_json::Value;

use crate::{HmacSha256, SigningKey};

/// What every seal's message starts with, so no seal is an approval's or an allowlist's.
const DOMAIN: &[u8] = b"cc-seal-v1";

fn mac_of(key: &SigningKey, record: &Value) -> Option<HmacSha256> {
    let mut text = String::new();
    crate::allowlist::canonical(record, &mut text);
    let mut mac = HmacSha256::new_from_slice(&key.0).ok()?;
    mac.update(DOMAIN);
    mac.update(&(text.len() as u64).to_be_bytes());
    mac.update(text.as_bytes());
    Some(mac)
}

/// The seal of `record` under `key`, as hex.
pub fn seal(key: &SigningKey, record: &Value) -> String {
    mac_of(key, record)
        .map(|m| hex::encode(m.finalize().into_bytes()))
        .unwrap_or_default()
}

/// Whether `given` is `record`'s seal under `key`: false for any change to the record, another key, or a
/// seal that is not hex.
pub fn sealed(key: &SigningKey, record: &Value, given: &str) -> bool {
    let Ok(given) = hex::decode(given) else {
        return false;
    };
    mac_of(key, record).is_some_and(|m| m.verify_slice(&given).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_seal_holds_for_its_record_alone_under_its_key() {
        let key = SigningKey::new([3; 32]);
        let record = json!({"words": "Check the notices", "budget": {"calls": 10}});
        let s = seal(&key, &record);
        assert_eq!(s.len(), 64);
        assert!(sealed(&key, &record, &s));
        // The same record with its keys in another order is the same record.
        let reordered: Value =
            serde_json::from_str(r#"{"budget": {"calls": 10}, "words": "Check the notices"}"#)
                .expect("json");
        assert!(sealed(&key, &reordered, &s));
        // One changed field, another key, or a seal that is not one: unsealed.
        assert!(!sealed(
            &key,
            &json!({"words": "Check the notices", "budget": {"calls": 11}}),
            &s
        ));
        assert!(!sealed(&SigningKey::new([4; 32]), &record, &s));
        assert!(!sealed(&key, &record, "not hex"));
        assert!(!sealed(&key, &record, ""));
    }
}
