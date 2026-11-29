use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_BYTES: usize = 512;

#[derive(Clone, Deserialize, Serialize, Debug)]
pub struct Device {
    pub id: Uuid,
    pub name: String,
    pub platform: String,
}

#[derive(Serialize, Deserialize)]
struct Beacon {
    protocol: String,
    version: u8,
    device: Device,
}

pub fn encode(device: Device) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(&Beacon {
        protocol: "airmesh".into(),
        version: 1,
        device,
    })
}

pub fn valid_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.len() <= 96
        && !name.chars().any(|c| {
            c.is_control() || matches!(c,'\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

pub fn decode(data: &[u8], local: Uuid) -> Option<Device> {
    if data.len() > MAX_BYTES {
        return None;
    }
    let b: Beacon = serde_json::from_slice(data).ok()?;
    (b.protocol == "airmesh"
        && b.version == 1
        && b.device.id != local
        && !b.device.id.is_nil()
        && valid_name(&b.device.name)
        && valid_name(&b.device.platform))
    .then_some(b.device)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wire_boundary() {
        let id = Uuid::new_v4();
        let local = Uuid::new_v4();
        let packet = encode(Device {
            id,
            name: "Desk".into(),
            platform: "linux".into(),
        })
        .unwrap();
        assert_eq!(decode(&packet, local).unwrap().id, id);
        assert!(decode(&packet, id).is_none());
        for (field, value) in [
            ("protocol", serde_json::json!("other")),
            ("version", serde_json::json!(2)),
        ] {
            let mut json: serde_json::Value = serde_json::from_slice(&packet).unwrap();
            json[field] = value;
            assert!(decode(&serde_json::to_vec(&json).unwrap(), local).is_none());
        }
        assert!(decode(b"invalid", local).is_none());
        assert!(decode(&[0; MAX_BYTES + 1], local).is_none());
        assert!(!valid_name("desk\n"));
    }
}
