use crate::record::CrashFrame;

const MAX_NAME: usize = 80;
const UNNAMED: &str = "other";

/// The folders whose files a record may name: HikariSub's own and the system's. A file from anywhere else can have a
/// name the user chose.
#[derive(Debug, Clone)]
pub struct NamedFolders(Vec<String>);

impl NamedFolders {
    pub fn around_program(program: &str) -> Self {
        let own = program
            .rfind(['/', '\\'])
            .map(|end| program[..end].to_owned());
        let system = if cfg!(windows) {
            std::env::var("SystemRoot").into_iter().collect()
        } else {
            ["/usr", "/lib", "/lib64"].map(str::to_owned).to_vec()
        };
        Self(own.into_iter().chain(system).collect())
    }

    fn name_of(&self, file: &str) -> Option<String> {
        let is_known = self
            .0
            .iter()
            .any(|folder| !folder.is_empty() && is_under(file, folder));
        let name = is_known.then(|| file.rsplit(['/', '\\']).next())??;
        let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-');
        let name: String = name
            .chars()
            .take(MAX_NAME)
            .map(|c| if plain(c) { c } else { '_' })
            .collect();
        (!name.is_empty()).then_some(name)
    }

    pub fn frame(&self, address: u64, module: Option<&Module>) -> CrashFrame {
        let Some(module) = module else {
            return CrashFrame::plain(UNNAMED, 0);
        };
        let offset = address.saturating_sub(module.base);
        match (self.name_of(&module.file), &module.debug_id) {
            (Some(name), Some(id)) => CrashFrame::named(name, offset, module.base, id.clone()),
            (Some(name), None) => CrashFrame::plain(name, offset),
            (None, _) => CrashFrame::plain(UNNAMED, offset),
        }
    }
}

fn is_under(file: &str, folder: &str) -> bool {
    file.get(..folder.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(folder))
        && matches!(file.as_bytes().get(folder.len()), Some(b'/' | b'\\'))
}

/// A program or library loaded into a process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub file: String,
    pub base: u64,
    pub debug_id: Option<String>,
}

/// The id crash symbols are filed under: 16 id bytes read as a little-endian GUID, then the age unless it is 0.
pub fn debug_id(id: &[u8], age: u32) -> String {
    let mut bytes = [0u8; 16];
    let used = id.len().min(bytes.len());
    bytes[..used].copy_from_slice(&id[..used]);
    let (a, b, c) = (
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        u16::from_le_bytes([bytes[4], bytes[5]]),
        u16::from_le_bytes([bytes[6], bytes[7]]),
    );
    let d = u16::from_be_bytes([bytes[8], bytes[9]]);
    let tail: String = bytes[10..].iter().map(|b| format!("{b:02x}")).collect();
    let age = if age == 0 {
        String::new()
    } else {
        format!("-{age:x}")
    };
    format!("{a:08x}-{b:04x}-{c:04x}-{d:04x}-{tail}{age}")
}
