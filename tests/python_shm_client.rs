//! M5 red tests — Rust-written SHM ring read back by the stdlib Python client.
//!
//! Runs `python3 python/trade_cn_shm.py --selftest <root>` and `--dump` against
//! a tmp SHM root produced by `ShmWriter`; no network, no third-party Python
//! packages.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use stock_a_spider::frame::Kind;
use stock_a_spider::shm::{ShmReader, ShmWriter};
use stock_a_spider::symbol_table::SymbolTable;

fn fixture() -> serde_json::Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/trade_cn_vectors.json"
    );
    let text = fs::read_to_string(path).expect("fixture exists");
    serde_json::from_str(&text).expect("fixture is valid JSON")
}

fn hex_decode(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap())
        .collect()
}

fn fixture_frame(name: &str) -> Vec<u8> {
    let vectors = fixture();
    hex_decode(vectors["frame"][name]["frame_hex"].as_str().unwrap())
}

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "trade-cn-m5-python-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn script_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("python")
        .join("trade_cn_shm.py")
}

fn run_python(root: &Path, args: &[&str]) -> (bool, serde_json::Value, String, String) {
    let output = Command::new("python3")
        .arg(script_path())
        .args(args)
        .arg(root)
        .output()
        .expect("python3 is required for the shm client test");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let value: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|error| {
        panic!(
            "python client printed non-JSON: {error}\nargs: {args:?}\nstdout: {stdout}\nstderr: {stderr}"
        )
    });
    (output.status.success(), value, stdout, stderr)
}

#[test]
fn python_client_selftest_and_dump_match_rust_writer() {
    let root = TempRoot::new("parity");
    let vectors = fixture();
    let symbols_json = vectors["symbols"]["json"].as_str().unwrap();
    let table = SymbolTable::parse(symbols_json).unwrap();
    let sha = table
        .save_atomic(&root.path().join("trade-cn-symbols.json"))
        .unwrap();
    assert_eq!(
        sha,
        vectors["symbols"]["sha256_prefix_be"].as_u64().unwrap()
    );

    let quote_frame = fixture_frame("quote");
    let fallback_frame = fixture_frame("fallback_quote");
    let tick_frame = fixture_frame("tick");
    let bar_frame = fixture_frame("bar");

    let mut quote_writer = ShmWriter::create(root.path(), Kind::Quote, 16, 512).unwrap();
    quote_writer.set_symbols_sha(sha).unwrap();
    quote_writer.write_frame(&quote_frame).unwrap();
    quote_writer.write_frame(&fallback_frame).unwrap();
    quote_writer.sync().unwrap();
    drop(quote_writer);

    let mut tick_writer = ShmWriter::create(root.path(), Kind::Tick, 8, 256).unwrap();
    tick_writer.set_symbols_sha(sha).unwrap();
    tick_writer.write_frame(&tick_frame).unwrap();
    tick_writer.sync().unwrap();
    drop(tick_writer);

    let mut bar_writer = ShmWriter::create(root.path(), Kind::Bar, 8, 256).unwrap();
    bar_writer.set_symbols_sha(sha).unwrap();
    bar_writer.write_frame(&bar_frame).unwrap();
    bar_writer.sync().unwrap();
    drop(bar_writer);

    // Rust view first; Python must report the same header/frames.
    let reader = ShmReader::open(root.path(), Kind::Quote).unwrap();
    assert_eq!(reader.write_count().unwrap(), 2);
    assert_eq!(reader.latest(1).unwrap().unwrap().header.seq, 42);
    assert_eq!(
        reader
            .latest_by_symbol("SSE:510300")
            .unwrap()
            .unwrap()
            .header
            .seq,
        5
    );
    drop(reader);

    let (success, report, stdout, stderr) = run_python(root.path(), &["--selftest"]);
    assert!(
        success,
        "python selftest failed: stdout={stdout} stderr={stderr}"
    );
    assert_eq!(report["ok"], true);
    assert_eq!(report["errors"], serde_json::json!([]));
    assert_eq!(
        report["symbols"],
        serde_json::json!({"1": "SSE:560010", "2": "SZSE:000001"})
    );

    let quote = &report["kinds"]["quote"];
    assert_eq!(quote["epoch"], 1);
    assert_eq!(quote["write_count"], 2);
    assert_eq!(quote["dropped"], 0);
    assert_eq!(quote["slot_count"], 16);
    assert_eq!(quote["slot_size"], 512);
    assert_eq!(quote["valid_frames"], 2);
    assert_eq!(quote["latest"]["symbol_id:1"]["seq"], 42);
    assert_eq!(
        quote["latest"]["symbol_id:1"]["len"],
        quote_frame.len() as u64
    );
    assert_eq!(
        quote["latest"]["symbol_id:1"]["ts_exchange_ms"],
        vectors["frame"]["quote"]["ts_exchange_ms"]
    );
    assert_eq!(quote["latest"]["symbol_id:1"]["symbol"], "SSE:560010");
    assert_eq!(quote["latest"]["topic:quote/SSE:510300"]["seq"], 5);
    assert_eq!(
        quote["latest"]["topic:quote/SSE:510300"]["len"],
        fallback_frame.len() as u64
    );
    assert_eq!(
        quote["latest"]["topic:quote/SSE:510300"]["symbol"],
        "SSE:510300"
    );

    let tick = &report["kinds"]["tick"];
    assert_eq!(tick["write_count"], 1);
    assert_eq!(tick["valid_frames"], 1);
    assert_eq!(tick["latest"]["symbol_id:2"]["seq"], 7);
    assert_eq!(tick["latest"]["symbol_id:2"]["symbol"], "SZSE:000001");

    let bar = &report["kinds"]["bar"];
    assert_eq!(bar["write_count"], 1);
    assert_eq!(bar["valid_frames"], 1);
    assert_eq!(bar["latest"]["symbol_id:1"]["seq"], 10);
    assert_eq!(bar["latest"]["symbol_id:1"]["symbol"], "SSE:560010");

    // --dump <root> <kind>: full decoded frames, oldest first.
    let output = Command::new("python3")
        .arg(script_path())
        .arg("--dump")
        .arg(root.path())
        .arg("quote")
        .output()
        .expect("python3 is required");
    assert!(
        output.status.success(),
        "python dump failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let dump: serde_json::Value = serde_json::from_slice(&output.stdout).expect("dump prints JSON");
    assert_eq!(dump["header"]["kind"], "quote");
    assert_eq!(dump["header"]["epoch"], 1);
    assert_eq!(dump["header"]["write_count"], 2);
    let frames = dump["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["header"]["seq"], 42);
    assert_eq!(frames[0]["header"]["symbol_id"], 1);
    assert_eq!(frames[0]["payload"]["symbol"], "SSE:560010");
    assert_eq!(frames[0]["payload"]["last_e8"], 1_234_567_890i64);
    assert_eq!(
        frames[0]["payload"]["total_amount_e8"],
        123_400_000_000_000i64
    );
    assert_eq!(frames[0]["payload"]["bids"].as_array().unwrap().len(), 5);
    assert_eq!(
        frames[0]["payload"]["bids"][0]["price_e8"],
        1_234_500_000i64
    );
    assert_eq!(frames[0]["payload"]["bids"][0]["volume"], 300);
    assert_eq!(frames[0]["payload"]["asks"].as_array().unwrap().len(), 5);
    assert_eq!(frames[1]["header"]["seq"], 5);
    assert_eq!(frames[1]["header"]["symbol_id"], 0);
    assert_eq!(frames[1]["payload"]["symbol"], "SSE:510300");
    assert_eq!(frames[1]["payload"]["last_e8"], 4_120_000_000i64);
    assert!(frames[1]["payload"]["bids"].as_array().unwrap().is_empty());
}

#[test]
fn python_selftest_rejects_corrupt_crc_nonzero() {
    use std::os::unix::fs::FileExt;

    let root = TempRoot::new("corrupt");
    let mut writer = ShmWriter::create(root.path(), Kind::Quote, 8, 512).unwrap();
    writer.write_frame(&fixture_frame("quote")).unwrap();
    writer.sync().unwrap();
    drop(writer);

    let path = root.path().join("trade-cn-quote.shm");
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    // Flip a payload byte inside slot 0 (offset 64 + 16 + 43).
    file.write_at(&[0xFFu8], 64 + 16 + 43).unwrap();
    drop(file);

    let (success, report, stdout, stderr) = run_python(root.path(), &["--selftest"]);
    assert!(
        !success,
        "selftest must exit non-zero on corrupt crc: {stdout} {stderr}"
    );
    assert_eq!(report["ok"], false);
    let errors = report["errors"].as_array().unwrap();
    assert!(
        errors.iter().any(|error| error
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains("crc")),
        "errors should mention crc: {errors:?}"
    );
}
