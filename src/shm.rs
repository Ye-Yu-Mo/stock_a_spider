//! 本地 SHM ring v1（`trade-cn-*.shm`），A 股统一帧分发。
//!
//! 布局与 `quant-core/docs/market-shm.md` §1–§3 / `docs/a-online-frame-contract.md` §4
//! 逐字节一致：
//! - 64B 大端文件头：`QMSM`/version=1/kind/header_len=64/slot_count/slot_size/
//!   epoch/write_count/dropped/symbols_sha/reserved(16B=0)；
//! - 槽偏移 `64 + index * (16 + slot_size)`：seqlock(u64, 偶稳奇写)/len(u32, 0=空)/
//!   crc32c(u32, 仅覆盖 `frame[0..len]`)/frame 字节（未用字节 0）；
//! - 单写多读、写者不阻塞；不引 unsafe/mmap（Rust 用 `FileExt` pread/pwrite）。

use std::fs::{self, File, OpenOptions};
use std::io::Read as _;
use std::os::unix::fs::{FileExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use prost::Message as _;

use crate::frame::{self, Bar, Frame, Gap, Kind, Quote, StreamKey, Tick};

/// SHM 文件头 magic（`QMSM`，大端 `0x514D534D`）。
pub const MAGIC: u32 = 0x514D_534D;
/// SHM 布局版本。
pub const VERSION: u8 = 1;
/// SHM 文件头字节长度。
pub const HEADER_LEN: usize = 64;
/// 槽头字节长度（seqlock 8 + len 4 + crc32c 4）。
pub const SLOT_HEADER_LEN: usize = 16;
/// 默认槽数（2^12）。
pub const DEFAULT_SLOT_COUNT: u32 = 4096;
/// 默认槽大小（字节）。
pub const DEFAULT_SLOT_SIZE: u32 = 2048;
/// 最小槽大小（字节）。
pub const MIN_SLOT_SIZE: u32 = 64;
/// 符号表文件名。
pub const SYMBOLS_FILE: &str = "trade-cn-symbols.json";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 错误类型。
#[derive(Debug, thiserror::Error)]
pub enum ShmError {
    /// I/O 错误。
    #[error("shm I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// 参数非法。
    #[error("invalid shm argument: {0}")]
    Invalid(String),
    /// 文件头/布局错误。
    #[error("shm header error: {0}")]
    Header(String),
    /// magic 不匹配。
    #[error("shm magic mismatch")]
    BadMagic,
    /// 版本不支持。
    #[error("unsupported shm version {0}")]
    BadVersion(u8),
    /// kind 不匹配。
    #[error("shm kind mismatch: expected {expected}, got {actual}")]
    KindMismatch {
        /// 期望 kind（由文件名/请求决定）。
        expected: Kind,
        /// 文件头里的 kind。
        actual: Kind,
    },
    /// 槽 CRC32C 不匹配。
    #[error("slot {index} crc mismatch: stored 0x{expected:08x}, computed 0x{actual:08x}")]
    BadCrc {
        /// 槽索引。
        index: u32,
        /// 槽头存储值。
        expected: u32,
        /// 实际计算值。
        actual: u32,
    },
    /// 帧解码/布局错误。
    #[error("shm frame error: {0}")]
    Frame(String),
    /// seqlock 不稳定（写入中/撕裂读），调用方可重试。
    #[error("shm slot seqlock unstable at offset {offset}")]
    Unstable {
        /// 槽文件偏移。
        offset: u64,
    },
    /// epoch 已变化（writer 重启），旧 reader 需重新打开。
    #[error("shm epoch changed: opened={opened}, current={current}")]
    Stale {
        /// 打开时 epoch。
        opened: u64,
        /// 当前 epoch。
        current: u64,
    },
}

/// 一次写入的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteStatus {
    /// 已写入，`write_count` 为写后累计值（从 1 开始）。
    Written {
        /// 写后累计帧数。
        write_count: u64,
    },
    /// 帧长超过 `slot_size`，丢弃并计入 `dropped`。
    Dropped {
        /// 帧字节数。
        len: usize,
        /// 槽大小。
        slot_size: u32,
    },
}

/// `read_since` 的结果。
#[derive(Debug, Clone, PartialEq)]
pub enum ReadOutcome {
    /// 没有新帧。
    Empty,
    /// 连续新帧（无 gap）。
    Frames(Vec<Frame>),
    /// 存在缺口/被覆盖：`lost` 列出缺失段（不补 0），`frames` 为剩余新帧。
    Overwritten {
        /// 缺失 seq 段（闭区间），按 seq 升序。
        lost: Vec<Gap>,
        /// 仍可读的新帧。
        frames: Vec<Frame>,
    },
}

/// 64 字节 SHM 文件头。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// 帧 kind（6/7/8）。
    pub kind: Kind,
    /// 槽数（2 的幂）。
    pub slot_count: u32,
    /// 每槽帧数据区大小。
    pub slot_size: u32,
    /// writer 启动代次（每次重启 +1）。
    pub epoch: u64,
    /// 累计成功写入帧数。
    pub write_count: u64,
    /// 累计因超长丢弃的帧数。
    pub dropped: u64,
    /// 符号表文件 SHA-256 前 8 字节（大端 u64）。
    pub symbols_sha: u64,
}

impl Header {
    /// 构造新头（epoch 由调用方给出；计数清零）。
    pub fn new(kind: Kind, slot_count: u32, slot_size: u32, epoch: u64) -> Result<Self, ShmError> {
        validate_geometry(slot_count, slot_size)?;
        Ok(Self {
            kind,
            slot_count,
            slot_size,
            epoch,
            write_count: 0,
            dropped: 0,
            symbols_sha: 0,
        })
    }

    /// 编码为 64 字节大端头（reserved 16B 补 0）。
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_LEN);
        bytes.extend_from_slice(&MAGIC.to_be_bytes());
        bytes.push(VERSION);
        bytes.push(self.kind.as_u8());
        bytes.extend_from_slice(&(HEADER_LEN as u16).to_be_bytes());
        bytes.extend_from_slice(&self.slot_count.to_be_bytes());
        bytes.extend_from_slice(&self.slot_size.to_be_bytes());
        bytes.extend_from_slice(&self.epoch.to_be_bytes());
        bytes.extend_from_slice(&self.write_count.to_be_bytes());
        bytes.extend_from_slice(&self.dropped.to_be_bytes());
        bytes.extend_from_slice(&self.symbols_sha.to_be_bytes());
        bytes.extend_from_slice(&[0u8; 16]);
        bytes
    }

    /// 从至少 64 字节数据解码并校验布局字段。
    pub fn decode(bytes: &[u8]) -> Result<Self, ShmError> {
        if bytes.len() < HEADER_LEN {
            return Err(ShmError::Header(format!(
                "header shorter than {HEADER_LEN} bytes: {}",
                bytes.len()
            )));
        }
        let magic = u32::from_be_bytes(bytes[0..4].try_into().expect("4 bytes"));
        if magic != MAGIC {
            return Err(ShmError::BadMagic);
        }
        let version = bytes[4];
        if version != VERSION {
            return Err(ShmError::BadVersion(version));
        }
        let kind = Kind::from_u8(bytes[5])
            .ok_or_else(|| ShmError::Header(format!("unknown shm kind {}", bytes[5])))?;
        let header_len = u16::from_be_bytes(bytes[6..8].try_into().expect("2 bytes"));
        if header_len as usize != HEADER_LEN {
            return Err(ShmError::Header(format!(
                "header_len {header_len} != {HEADER_LEN}"
            )));
        }
        let slot_count = u32::from_be_bytes(bytes[8..12].try_into().expect("4 bytes"));
        let slot_size = u32::from_be_bytes(bytes[12..16].try_into().expect("4 bytes"));
        validate_geometry(slot_count, slot_size)?;
        Ok(Self {
            kind,
            slot_count,
            slot_size,
            epoch: u64::from_be_bytes(bytes[16..24].try_into().expect("8 bytes")),
            write_count: u64::from_be_bytes(bytes[24..32].try_into().expect("8 bytes")),
            dropped: u64::from_be_bytes(bytes[32..40].try_into().expect("8 bytes")),
            symbols_sha: u64::from_be_bytes(bytes[40..48].try_into().expect("8 bytes")),
        })
    }
}

fn validate_geometry(slot_count: u32, slot_size: u32) -> Result<(), ShmError> {
    if slot_count == 0 || !slot_count.is_power_of_two() {
        return Err(ShmError::Header(format!(
            "slot_count {slot_count} must be a power of two"
        )));
    }
    if slot_size < MIN_SLOT_SIZE {
        return Err(ShmError::Header(format!(
            "slot_size {slot_size} smaller than minimum {MIN_SLOT_SIZE}"
        )));
    }
    Ok(())
}

/// SHM kind → 文件名。
pub fn file_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Quote => "trade-cn-quote.shm",
        Kind::Tick => "trade-cn-tick.shm",
        Kind::Bar => "trade-cn-bar.shm",
    }
}

/// 槽文件偏移：`64 + index * (16 + slot_size)`。
pub fn slot_offset(index: u32, slot_size: u32) -> u64 {
    HEADER_LEN as u64 + u64::from(index) * (SLOT_HEADER_LEN as u64 + u64::from(slot_size))
}

/// ring 文件期望字节数。
pub fn expected_file_len(slot_count: u32, slot_size: u32) -> u64 {
    HEADER_LEN as u64 + u64::from(slot_count) * (SLOT_HEADER_LEN as u64 + u64::from(slot_size))
}

/// 默认 SHM 根目录：`TRADE_CN_SHM_ROOT` → `/dev/shm/trade-cn`（存在 `/dev/shm` 时）
/// → `$TMPDIR/trade-cn`（macOS/无 `/dev/shm` 回退）。
pub fn default_root() -> PathBuf {
    if let Some(root) = std::env::var_os("TRADE_CN_SHM_ROOT") {
        if !root.is_empty() {
            return PathBuf::from(root);
        }
    }
    let dev_shm = Path::new("/dev/shm");
    if dev_shm.is_dir() {
        return dev_shm.join("trade-cn");
    }
    let tmp = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    tmp.join("trade-cn")
}

/// 解析根目录：显式覆盖优先，否则 [`default_root`]。
pub fn resolve_root(override_root: Option<&Path>) -> PathBuf {
    match override_root {
        Some(path) => path.to_path_buf(),
        None => default_root(),
    }
}

/// 符号表文件路径（`<root>/trade-cn-symbols.json`）。
pub fn symbols_path(root: &Path) -> PathBuf {
    root.join(SYMBOLS_FILE)
}

/// ring 写者（单写者；写者不阻塞）。
pub struct ShmWriter {
    path: PathBuf,
    kind: Kind,
    file: File,
    header: Header,
}

impl ShmWriter {
    /// 创建/打开 ring：
    /// - 既有文件几何匹配 → 保留槽内容/计数、normalise 奇数 seqlock、epoch+1 原地写；
    /// - 不匹配或损坏 → 同目录临时文件 + rename 原子重建（epoch 仍 +1）；
    /// - 根目录 0700，文件 0600。
    pub fn create(
        root: &Path,
        kind: Kind,
        slot_count: u32,
        slot_size: u32,
    ) -> Result<Self, ShmError> {
        validate_geometry(slot_count, slot_size)?;
        fs::create_dir_all(root)?;
        fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
        let path = root.join(file_name(kind));
        let expected_len = expected_file_len(slot_count, slot_size);

        let mut existing_header: Option<Header> = None;
        let mut can_reuse = false;
        if let Ok(metadata) = fs::metadata(&path) {
            if metadata.is_file() {
                let mut buf = [0u8; HEADER_LEN];
                if let Ok(mut file) = File::open(&path) {
                    if file.read_exact(&mut buf).is_ok() {
                        if let Ok(header) = Header::decode(&buf) {
                            if header.kind == kind
                                && header.slot_count == slot_count
                                && header.slot_size == slot_size
                                && metadata.len() == expected_len
                            {
                                can_reuse = true;
                            }
                            existing_header = Some(header);
                        }
                    }
                }
            }
        }

        if can_reuse {
            let file = OpenOptions::new().read(true).write(true).open(&path)?;
            let mut header = existing_header.expect("reuse requires decoded header");
            header.epoch = header
                .epoch
                .checked_add(1)
                .ok_or_else(|| ShmError::Header("epoch overflow".into()))?;
            // normalise 奇数 seqlock（崩溃遗留的写入中状态）：+1 变偶数，保留槽内容。
            for index in 0..slot_count {
                let offset = slot_offset(index, slot_size);
                let mut lock = [0u8; 8];
                file.read_exact_at(&mut lock, offset)?;
                let seqlock = u64::from_be_bytes(lock);
                if seqlock % 2 == 1 {
                    file.write_all_at(&seqlock.wrapping_add(1).to_be_bytes(), offset)?;
                }
            }
            file.write_all_at(&header.encode(), 0)?;
            return Ok(Self {
                path,
                kind,
                file,
                header,
            });
        }

        let previous_epoch = existing_header.map(|header| header.epoch).unwrap_or(0);
        let epoch = previous_epoch
            .checked_add(1)
            .ok_or_else(|| ShmError::Header("epoch overflow".into()))?;
        let header = Header {
            kind,
            slot_count,
            slot_size,
            epoch,
            write_count: 0,
            dropped: 0,
            symbols_sha: 0,
        };
        let tmp_path = temp_path(root, file_name(kind));
        let build = (|| -> Result<(), ShmError> {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)?;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
            file.write_all_at(&header.encode(), 0)?;
            file.set_len(expected_len)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp_path, &path)?;
            Ok(())
        })();
        if let Err(error) = build {
            let _ = fs::remove_file(&tmp_path);
            return Err(error);
        }
        let file = OpenOptions::new().read(true).write(true).open(&path)?;
        Ok(Self {
            path,
            kind,
            file,
            header,
        })
    }

    /// 文件路径。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// ring kind。
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// 当前 epoch。
    pub fn epoch(&self) -> u64 {
        self.header.epoch
    }

    /// 当前累计写入帧数。
    pub fn write_count(&self) -> u64 {
        self.header.write_count
    }

    /// 当前累计丢弃帧数。
    pub fn dropped(&self) -> u64 {
        self.header.dropped
    }

    /// 设置符号表文件 SHA-256 前缀并写入文件头。
    pub fn set_symbols_sha(&mut self, symbols_sha: u64) -> Result<(), ShmError> {
        self.header.symbols_sha = symbols_sha;
        self.write_header()
    }

    /// 写入一帧：`len > slot_size` 丢弃并 `dropped += 1`；否则按 seqlock
    /// 奇→写 len/crc/frame（剩余字节补 0）→偶，槽索引取写前 `write_count % slot_count`。
    pub fn write_frame(&mut self, bytes: &[u8]) -> Result<WriteStatus, ShmError> {
        let len = bytes.len();
        if len == 0 {
            return Err(ShmError::Invalid("cannot write an empty frame".into()));
        }
        let slot_size = self.header.slot_size;
        if len > slot_size as usize {
            self.header.dropped = self.header.dropped.saturating_add(1);
            self.write_header()?;
            return Ok(WriteStatus::Dropped { len, slot_size });
        }
        let index = (self.header.write_count % u64::from(self.header.slot_count)) as u32;
        let offset = slot_offset(index, slot_size);

        let mut lock = [0u8; 8];
        self.file.read_exact_at(&mut lock, offset)?;
        let seqlock = u64::from_be_bytes(lock);
        let odd = if seqlock % 2 == 0 {
            seqlock.wrapping_add(1)
        } else {
            seqlock
        };
        let even = odd.wrapping_add(1);

        // seqlock 奇数（写入中）。
        self.file.write_all_at(&odd.to_be_bytes(), offset)?;

        // len/crc/frame + 0 填充（一次写入 8 + slot_size 字节）。
        let mut body = vec![0u8; 8 + slot_size as usize];
        body[0..4].copy_from_slice(&(len as u32).to_be_bytes());
        body[4..8].copy_from_slice(&frame::crc32c(bytes).to_be_bytes());
        body[8..8 + len].copy_from_slice(bytes);
        self.file.write_all_at(&body, offset + 8)?;

        // seqlock 偶数（稳定）。
        self.file.write_all_at(&even.to_be_bytes(), offset)?;

        self.header.write_count = self
            .header
            .write_count
            .checked_add(1)
            .ok_or_else(|| ShmError::Header("write_count overflow".into()))?;
        self.write_header()?;
        Ok(WriteStatus::Written {
            write_count: self.header.write_count,
        })
    }

    /// 落盘同步。
    pub fn sync(&self) -> Result<(), ShmError> {
        self.file.sync_all()?;
        Ok(())
    }

    fn write_header(&self) -> Result<(), ShmError> {
        self.file.write_all_at(&self.header.encode(), 0)?;
        Ok(())
    }
}

fn temp_path(root: &Path, file_name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    root.join(format!(
        ".{file_name}.tmp.{}.{nanos}.{counter}",
        std::process::id()
    ))
}

/// ring 读者（只读、多读者安全）。
pub struct ShmReader {
    path: PathBuf,
    kind: Kind,
    slot_count: u32,
    slot_size: u32,
    opened_epoch: u64,
    file: File,
}

impl ShmReader {
    /// 打开并校验文件头（magic/version/kind/header_len/geometry/文件长度）。
    pub fn open(root: &Path, kind: Kind) -> Result<Self, ShmError> {
        let path = root.join(file_name(kind));
        let file = File::open(&path)?;
        let len = file.metadata()?.len();
        if len < HEADER_LEN as u64 {
            return Err(ShmError::Header(format!(
                "ring file shorter than header: {len} bytes"
            )));
        }
        let mut buf = [0u8; HEADER_LEN];
        file.read_exact_at(&mut buf, 0)?;
        let header = Header::decode(&buf)?;
        if header.kind != kind {
            return Err(ShmError::KindMismatch {
                expected: kind,
                actual: header.kind,
            });
        }
        let expected = expected_file_len(header.slot_count, header.slot_size);
        if len != expected {
            return Err(ShmError::Header(format!(
                "ring file length {len} != expected {expected}"
            )));
        }
        Ok(Self {
            path,
            kind,
            slot_count: header.slot_count,
            slot_size: header.slot_size,
            opened_epoch: header.epoch,
            file,
        })
    }

    /// 文件路径。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// ring kind。
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// 当前文件头（从磁盘读取最新值）。
    pub fn header(&self) -> Result<Header, ShmError> {
        self.read_header()
    }

    /// 当前 epoch。
    pub fn epoch(&self) -> Result<u64, ShmError> {
        Ok(self.read_header()?.epoch)
    }

    /// 当前 `write_count`。
    pub fn write_count(&self) -> Result<u64, ShmError> {
        Ok(self.read_header()?.write_count)
    }

    /// 当前 `dropped`。
    pub fn dropped(&self) -> Result<u64, ShmError> {
        Ok(self.read_header()?.dropped)
    }

    /// 当前 `symbols_sha`。
    pub fn symbols_sha(&self) -> Result<u64, ShmError> {
        Ok(self.read_header()?.symbols_sha)
    }

    /// 最新一帧中匹配 `symbol_id` 的帧（按写入顺序最新优先）。
    pub fn latest(&self, symbol_id: u16) -> Result<Option<Frame>, ShmError> {
        let header = self.checked_header()?;
        let slot_count = u64::from(self.slot_count);
        let span = header.write_count.min(slot_count);
        for k in 0..span {
            let position = header.write_count - k;
            let index = ((position - 1) % slot_count) as u32;
            if let Some(frame) = self.read_slot(index)?
                && frame.header.symbol_id == symbol_id
            {
                return Ok(Some(frame));
            }
        }
        Ok(None)
    }

    /// 最新一帧中 payload symbol 等于 `canonical` 的帧（覆盖 interned 与
    /// `symbol_id=0` fallback）。
    pub fn latest_by_symbol(&self, canonical: &str) -> Result<Option<Frame>, ShmError> {
        let header = self.checked_header()?;
        let slot_count = u64::from(self.slot_count);
        let span = header.write_count.min(slot_count);
        for k in 0..span {
            let position = header.write_count - k;
            let index = ((position - 1) % slot_count) as u32;
            if let Some(frame) = self.read_slot(index)? {
                let symbol = payload_symbol(&frame)?;
                if symbol == canonical {
                    return Ok(Some(frame));
                }
            }
        }
        Ok(None)
    }

    /// 保留窗口内所有有效帧（按写入时间从旧到新；M7 录制器/运维扫描用）。
    pub fn retained_frames(&self) -> Result<Vec<Frame>, ShmError> {
        let header = self.checked_header()?;
        self.frames_for_header(&header)
    }

    /// 读取某流 `seq` 之后的帧：
    /// - 过滤 `StreamKey::SymbolId(id)` 或 fallback `StreamKey::Topic(<kind>/<symbol>)`；
    /// - `lost` 列出所有 seq 缺口（含环覆盖导致的前缀丢失），不补 0；
    /// - 无缺口返回 `Frames`，有缺口返回 `Overwritten`；无新帧返回 `Empty`。
    pub fn read_since(&self, seq: u64, key: StreamKey) -> Result<ReadOutcome, ShmError> {
        let header = self.checked_header()?;
        let topic_symbol = match &key {
            StreamKey::SymbolId(_) => None,
            StreamKey::Topic(topic) => {
                let (topic_kind, symbol) = topic.split_once('/').ok_or_else(|| {
                    ShmError::Invalid(format!("malformed stream topic `{topic}`"))
                })?;
                if topic_kind != self.kind.as_str() {
                    return Err(ShmError::Invalid(format!(
                        "topic kind `{topic_kind}` does not match ring kind {}",
                        self.kind
                    )));
                }
                if symbol.is_empty() {
                    return Err(ShmError::Invalid(format!(
                        "stream topic `{topic}` has empty symbol"
                    )));
                }
                Some(symbol.to_string())
            }
        };
        let all = self.frames_for_header(&header)?;
        let wrapped = header.write_count > u64::from(self.slot_count);
        let mut frames = Vec::new();
        let mut lost = Vec::new();
        let mut expected = seq.saturating_add(1);
        for frame in all {
            let matches = match (&key, &topic_symbol) {
                (StreamKey::SymbolId(id), _) => frame.header.symbol_id == *id,
                (StreamKey::Topic(_), Some(symbol)) => {
                    frame.header.symbol_id == 0 && payload_symbol(&frame)? == *symbol
                }
                (StreamKey::Topic(_), None) => false,
            };
            if !matches {
                continue;
            }
            let got = frame.header.seq;
            if got <= seq || got < expected {
                continue;
            }
            if got > expected {
                // `seq == 0` 表示首次订阅：若 ring 未环绕（保留窗口即完整历史），
                // 首帧之前的序号属于更早的流起点，不算丢失；环绕后则确认为丢失。
                let suppress_initial_gap = seq == 0 && !wrapped && frames.is_empty();
                if !suppress_initial_gap {
                    lost.push(Gap {
                        from: expected,
                        to: got - 1,
                    });
                }
            }
            expected = got.saturating_add(1);
            frames.push(frame);
        }
        if frames.is_empty() && lost.is_empty() {
            Ok(ReadOutcome::Empty)
        } else if lost.is_empty() {
            Ok(ReadOutcome::Frames(frames))
        } else {
            Ok(ReadOutcome::Overwritten { lost, frames })
        }
    }

    fn read_header(&self) -> Result<Header, ShmError> {
        // 每次按路径打开，确保 ring 被原子重建（rename 新 inode）后能观察到新头。
        let file = File::open(&self.path)?;
        let mut buf = [0u8; HEADER_LEN];
        file.read_exact_at(&mut buf, 0)?;
        Header::decode(&buf)
    }

    fn checked_header(&self) -> Result<Header, ShmError> {
        let header = self.read_header()?;
        if header.epoch != self.opened_epoch {
            return Err(ShmError::Stale {
                opened: self.opened_epoch,
                current: header.epoch,
            });
        }
        Ok(header)
    }

    fn frames_for_header(&self, header: &Header) -> Result<Vec<Frame>, ShmError> {
        let wc = header.write_count;
        let slot_count = u64::from(self.slot_count);
        let oldest = if wc > slot_count {
            wc - slot_count + 1
        } else {
            1
        };
        let mut frames = Vec::new();
        if wc == 0 {
            return Ok(frames);
        }
        for position in oldest..=wc {
            let index = ((position - 1) % slot_count) as u32;
            if let Some(frame) = self.read_slot(index)? {
                frames.push(frame);
            }
        }
        Ok(frames)
    }

    fn read_slot(&self, index: u32) -> Result<Option<Frame>, ShmError> {
        let offset = slot_offset(index, self.slot_size);
        let mut lock = [0u8; 8];
        self.file.read_exact_at(&mut lock, offset)?;
        let seqlock_before = u64::from_be_bytes(lock);
        if seqlock_before % 2 == 1 {
            return Err(ShmError::Unstable { offset });
        }
        let mut slot_header = [0u8; 8];
        self.file.read_exact_at(&mut slot_header, offset + 8)?;
        let len = u32::from_be_bytes(slot_header[0..4].try_into().expect("4 bytes"));
        let stored_crc = u32::from_be_bytes(slot_header[4..8].try_into().expect("4 bytes"));
        if len == 0 {
            let mut lock_after = [0u8; 8];
            self.file.read_exact_at(&mut lock_after, offset)?;
            if u64::from_be_bytes(lock_after) != seqlock_before {
                return Err(ShmError::Unstable { offset });
            }
            return Ok(None);
        }
        if len > self.slot_size {
            return Err(ShmError::Frame(format!(
                "slot {index} len {len} exceeds slot_size {}",
                self.slot_size
            )));
        }
        let mut frame_bytes = vec![0u8; len as usize];
        self.file
            .read_exact_at(&mut frame_bytes, offset + SLOT_HEADER_LEN as u64)?;
        let mut lock_after = [0u8; 8];
        self.file.read_exact_at(&mut lock_after, offset)?;
        if u64::from_be_bytes(lock_after) != seqlock_before {
            return Err(ShmError::Unstable { offset });
        }
        let actual_crc = frame::crc32c(&frame_bytes);
        if actual_crc != stored_crc {
            return Err(ShmError::BadCrc {
                index,
                expected: stored_crc,
                actual: actual_crc,
            });
        }
        let frame = Frame::decode(&frame_bytes)
            .map_err(|error| ShmError::Frame(format!("slot {index}: {error}")))?;
        if frame.header.kind != self.kind {
            return Err(ShmError::Frame(format!(
                "slot {index}: frame kind {} does not match ring kind {}",
                frame.header.kind, self.kind
            )));
        }
        Ok(Some(frame))
    }
}

fn payload_symbol(frame: &Frame) -> Result<String, ShmError> {
    let result = match frame.header.kind {
        Kind::Quote => Quote::decode(frame.payload.as_slice()).map(|message| message.symbol),
        Kind::Tick => Tick::decode(frame.payload.as_slice()).map(|message| message.symbol),
        Kind::Bar => Bar::decode(frame.payload.as_slice()).map(|message| message.symbol),
    };
    result.map_err(|error| ShmError::Frame(format!("payload protobuf decode failed: {error}")))
}
