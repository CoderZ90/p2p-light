use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub(super) type Secret = [u8; 32];

#[derive(Serialize, Deserialize)]
pub(super) struct SentTrust {
    pub name: String,
    pub fingerprint: String,
    pub secret: Secret,
}

#[derive(Default, Serialize)]
pub struct PairedDevice {
    id: Uuid,
    name: String,
    send: bool,
    receive: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct ReceiveTrust {
    pub name: String,
    pub secret: Secret,
}

#[derive(Default)]
pub(super) struct Store {
    folder: Option<PathBuf>,
}

impl Store {
    pub fn new(dir: &Path) -> Self {
        Self {
            folder: Some(dir.join("trusted-devices")),
        }
    }

    pub fn available(&self) -> bool {
        self.folder.is_some()
    }

    pub fn outbound(&self, id: Uuid) -> io::Result<Option<SentTrust>> {
        self.read(id, "send")
    }

    pub fn inbound(&self, id: Uuid) -> io::Result<Option<ReceiveTrust>> {
        self.read(id, "receive")
    }

    pub fn remember_receiver(&self, id: Uuid, trust: &SentTrust) -> io::Result<()> {
        self.write(id, "send", trust)
    }

    pub fn remember_sender(&self, id: Uuid, trust: &ReceiveTrust) -> io::Result<()> {
        // This is called only after a fresh code exchange and explicit receiver consent.
        let path = self.path(id, "receive").ok_or(io::ErrorKind::NotFound)?;
        stage(&path, trust)?.persist(path).map_err(|error| error.error)?;
        Ok(())
    }

    pub fn forget(&self, id: Uuid) -> io::Result<()> {
        for direction in ["send", "receive"] {
            if let Some(path) = self.path(id, direction) {
                match fs::remove_file(path) {
                    Ok(()) => {}
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => return Err(err),
                }
            }
        }
        Ok(())
    }

    pub fn paired_devices(&self) -> io::Result<Vec<PairedDevice>> {
        let Some(folder) = &self.folder else {
            return Ok(Vec::new());
        };
        let files = match fs::read_dir(folder) {
            Ok(files) => files,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err),
        };
        let mut devices = BTreeMap::<Uuid, PairedDevice>::new();
        for file in files {
            let filename = file?.file_name();
            let Some((direction, id)) = filename
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|name| name.split_once('-'))
            else {
                continue;
            };
            let Ok(id) = Uuid::parse_str(id) else {
                continue;
            };
            let device = devices.entry(id).or_insert_with(|| PairedDevice {
                id,
                ..Default::default()
            });
            match direction {
                "send" => {
                    if let Some(peer) = self.outbound(id).ok().flatten() {
                        device.name = peer.name;
                        device.fingerprint = Some(peer.fingerprint);
                        device.send = true;
                    }
                }
                "receive" => {
                    if let Some(peer) = self.inbound(id).ok().flatten() {
                        if !device.send {
                            device.name = peer.name;
                        }
                        device.receive = true;
                    }
                }
                _ => {}
            }
        }
        Ok(devices.into_values().filter(|device| device.send || device.receive).collect())
    }

    fn path(&self, id: Uuid, direction: &str) -> Option<PathBuf> {
        self.folder
            .as_ref()
            .map(|dir| dir.join(format!("{direction}-{id}.json")))
    }

    fn read<T: DeserializeOwned>(&self, id: Uuid, direction: &str) -> io::Result<Option<T>> {
        match self.path(id, direction) {
            Some(path) => read(&path),
            None => Ok(None),
        }
    }

    fn write<T: Serialize>(&self, id: Uuid, direction: &str, value: &T) -> io::Result<()> {
        let path = self.path(id, direction).ok_or(io::ErrorKind::NotFound)?;
        let file = stage(&path, value)?;
        file.persist_noclobber(path).map_err(|err| err.error)?;
        Ok(())
    }
}

pub(super) fn read<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let mut content = Vec::new();
    file.take(8193).read_to_end(&mut content)?;
    if content.len() > 8192 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(serde_json::from_slice(&content)?))
}

pub(super) fn stage<T: Serialize>(path: &Path, value: &T) -> io::Result<tempfile::NamedTempFile> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut temp, value)?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    Ok(temp)
}
