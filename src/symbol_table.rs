//! `trade-cn-symbols.json` v1 符号表（A 股 interned u16）。
//!
//! 格式：`{"version":1,"symbols":{"1":"SSE:560010",...}}`。
//! id 由 writer 分配并持久化：append-only、不复用；`0` 是 fallback 哨兵，
//! 永不分配。符号表文件 bytes 的 SHA-256 前 8 字节（大端 u64）写入 SHM 头
//! `symbols_sha`。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use sha2::{Digest as _, Sha256};

/// 符号表错误。
#[derive(Debug)]
pub enum SymbolTableError {
    /// I/O 错误。
    Io(std::io::Error),
    /// JSON 格式/字段非法。
    Format(String),
    /// 表内容非法（id=0、重复 id/名、空名、溢出等）。
    Invalid(String),
}

impl fmt::Display for SymbolTableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SymbolTableError::Io(error) => write!(f, "symbol table I/O error: {error}"),
            SymbolTableError::Format(message) => write!(f, "symbol table format error: {message}"),
            SymbolTableError::Invalid(message) => write!(f, "symbol table invalid: {message}"),
        }
    }
}

impl std::error::Error for SymbolTableError {}

impl From<std::io::Error> for SymbolTableError {
    fn from(error: std::io::Error) -> Self {
        SymbolTableError::Io(error)
    }
}

/// JSON 里的 `symbols` 映射：拒绝重复 key、非字符串值、非法 id。
struct UniqueSymbolMap(BTreeMap<u16, String>);

impl<'de> Deserialize<'de> for UniqueSymbolMap {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct SymbolMapVisitor;

        impl<'de> Visitor<'de> for SymbolMapVisitor {
            type Value = UniqueSymbolMap;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter
                    .write_str("a JSON object mapping positive u16 ids to non-empty symbol names")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut entries = BTreeMap::new();
                while let Some((key, value)) = map.next_entry::<String, String>()? {
                    let id: u32 = key.parse().map_err(|_| {
                        de::Error::custom(format!("symbol id `{key}` is not a decimal integer"))
                    })?;
                    if id == 0 || id > u32::from(u16::MAX) {
                        return Err(de::Error::custom(format!(
                            "symbol id {id} out of range 1..=65535"
                        )));
                    }
                    if key != id.to_string() {
                        return Err(de::Error::custom(format!(
                            "symbol id key `{key}` is not canonical decimal"
                        )));
                    }
                    let id = id as u16;
                    if entries.insert(id, value).is_some() {
                        return Err(de::Error::custom(format!("duplicate symbol id {id}")));
                    }
                }
                Ok(UniqueSymbolMap(entries))
            }
        }

        deserializer.deserialize_map(SymbolMapVisitor)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSymbolTable {
    version: u32,
    symbols: UniqueSymbolMap,
}

/// A 股符号表：id ↔ canonical symbol，append-only、不复用。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SymbolTable {
    by_id: BTreeMap<u16, String>,
    by_name: HashMap<String, u16>,
}

impl SymbolTable {
    /// 从 `(id, name)` 列表构造并校验（id≠0、id 唯一、名非空、名唯一）。
    pub fn new(entries: Vec<(u16, String)>) -> Result<Self, SymbolTableError> {
        let mut by_id = BTreeMap::new();
        let mut by_name = HashMap::new();
        for (id, name) in entries {
            if id == 0 {
                return Err(SymbolTableError::Invalid(
                    "symbol id 0 is reserved for fallback".into(),
                ));
            }
            if name.is_empty() {
                return Err(SymbolTableError::Invalid(format!(
                    "symbol name for id {id} is empty"
                )));
            }
            if by_id.insert(id, name.clone()).is_some() {
                return Err(SymbolTableError::Invalid(format!(
                    "duplicate symbol id {id}"
                )));
            }
            if by_name.insert(name.clone(), id).is_some() {
                return Err(SymbolTableError::Invalid(format!(
                    "duplicate symbol name `{name}`"
                )));
            }
        }
        Ok(Self { by_id, by_name })
    }

    /// 解析 v1 JSON。
    pub fn parse(json: &str) -> Result<Self, SymbolTableError> {
        let raw: RawSymbolTable = serde_json::from_str(json)
            .map_err(|error| SymbolTableError::Format(error.to_string()))?;
        if raw.version != 1 {
            return Err(SymbolTableError::Format(format!(
                "unsupported symbol table version {}",
                raw.version
            )));
        }
        let entries: Vec<(u16, String)> = raw.symbols.0.into_iter().collect();
        Self::new(entries)
    }

    /// 从文件加载。
    pub fn load(path: &Path) -> Result<Self, SymbolTableError> {
        let text = fs::read_to_string(path)?;
        Self::parse(&text)
    }

    /// 确定性序列化为 v1 JSON（id 升序）。
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"version\":1,\"symbols\":{");
        for (index, (id, name)) in self.by_id.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push('"');
            out.push_str(&id.to_string());
            out.push_str("\":\"");
            for ch in name.chars() {
                match ch {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 => {
                        out.push_str(&format!("\\u{:04x}", c as u32));
                    }
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        out.push_str("}}");
        out
    }

    /// 原子写盘（同目录临时文件 + rename，0600），返回文件 bytes 的
    /// SHA-256 前 8 字节（大端 u64）。
    pub fn save_atomic(&self, path: &Path) -> Result<u64, SymbolTableError> {
        let bytes = self.to_json();
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("trade-cn-symbols.json");
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{nanos}", std::process::id()));
        let result = (|| -> Result<(), SymbolTableError> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)?;
            file.write_all(bytes.as_bytes())?;
            file.sync_all()?;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            drop(file);
            fs::rename(&tmp_path, path)?;
            Ok(())
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(&tmp_path);
            return Err(error);
        }
        Ok(sha256_prefix_be(bytes.as_bytes()))
    }

    /// canonical name → id。
    pub fn id_of(&self, name: &str) -> Option<u16> {
        self.by_name.get(name).copied()
    }

    /// id → canonical name；id=0 永远返回 `None`。
    pub fn name_of(&self, id: u16) -> Option<&str> {
        self.by_id.get(&id).map(String::as_str)
    }

    /// 按 id 升序迭代 `(id, name)`。
    pub fn iter(&self) -> impl Iterator<Item = (u16, &str)> {
        self.by_id.iter().map(|(id, name)| (*id, name.as_str()))
    }

    /// 表项数。
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    /// 是否为空表。
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// 解析 canonical symbol 的 id；未命中返回 `(0, true)`（fallback，
    /// 不分配、不修改表），命中返回 `(id, false)`。
    pub fn resolve_or_fallback(&self, canonical: &str) -> (u16, bool) {
        match self.by_name.get(canonical) {
            Some(id) => (*id, false),
            None => (0, true),
        }
    }

    /// 追加新标的（append-only，id = 既有 max+1；不复用空洞）。
    /// 重复名、空名、u16 溢出返回错误且不修改表。
    pub fn add(&mut self, name: &str) -> Result<u16, SymbolTableError> {
        if name.is_empty() {
            return Err(SymbolTableError::Invalid("symbol name is empty".into()));
        }
        if self.by_name.contains_key(name) {
            return Err(SymbolTableError::Invalid(format!(
                "duplicate symbol name `{name}`"
            )));
        }
        let next = match self.by_id.keys().next_back() {
            Some(max) => max
                .checked_add(1)
                .ok_or_else(|| SymbolTableError::Invalid("symbol id u16 overflow".into()))?,
            None => 1,
        };
        if next == 0 {
            return Err(SymbolTableError::Invalid("symbol id u16 overflow".into()));
        }
        self.by_id.insert(next, name.to_string());
        self.by_name.insert(name.to_string(), next);
        Ok(next)
    }

    /// 已有则返回 id，否则追加并返回新 id（幂等）。
    pub fn ensure(&mut self, name: &str) -> Result<u16, SymbolTableError> {
        if let Some(id) = self.by_name.get(name) {
            return Ok(*id);
        }
        self.add(name)
    }
}

/// 符号表文件 bytes 的 SHA-256 前 8 字节（大端 u64）。
pub fn sha256_prefix_be(bytes: &[u8]) -> u64 {
    let digest = Sha256::digest(bytes);
    let mut prefix = [0u8; 8];
    prefix.copy_from_slice(&digest[..8]);
    u64::from_be_bytes(prefix)
}

/// 合并 watchlist 与既有符号表的注册表：已有 id 不变，新代码按 max+1 追加。
#[derive(Debug, Clone, Default)]
pub struct SymbolRegistry {
    table: SymbolTable,
}

impl SymbolRegistry {
    /// 用既有表构造。
    pub fn new(table: SymbolTable) -> Self {
        Self { table }
    }

    /// 合并 watchlist（重名跳过，新名 append）；返回是否有变更。
    pub fn merge_watchlist(&mut self, watchlist: &[String]) -> Result<bool, SymbolTableError> {
        let before = self.table.len();
        let mut seen: HashSet<String> = HashSet::new();
        for name in watchlist {
            if name.is_empty() {
                return Err(SymbolTableError::Invalid(
                    "watchlist symbol is empty".into(),
                ));
            }
            if !seen.insert(name.clone()) {
                continue;
            }
            self.table.ensure(name)?;
        }
        Ok(self.table.len() != before)
    }

    /// 当前表。
    pub fn table(&self) -> &SymbolTable {
        &self.table
    }

    /// 当前表（可变）。
    pub fn table_mut(&mut self) -> &mut SymbolTable {
        &mut self.table
    }

    /// 解析 canonical symbol；未命中返回 `(0, true)` fallback。
    pub fn resolve_or_fallback(&self, canonical: &str) -> (u16, bool) {
        self.table.resolve_or_fallback(canonical)
    }

    /// 取出内部表。
    pub fn into_table(self) -> SymbolTable {
        self.table
    }
}
