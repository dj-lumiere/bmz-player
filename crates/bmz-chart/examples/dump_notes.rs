//! Writes the playable notes of charts as JSON lines, for difficulty estimation.
//!
//! Usage: `cargo run --release -p bmz-chart --example dump_notes -- <chart>... > notes.jsonl`
//! Each line holds the file, key mode, bar line times (ms) and the notes as
//! `[time_ms, lane, kind]` with kind 0 tap, 1 long note start, 2 long note end, 3 mine.
//! A `#RANDOM` chart is read with a fixed seed.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use bmz_chart::import::{AssetLookup, BmsRandomSource, import_chart_with_assets};
use bmz_chart::model::NoteKind;

fn main() {
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    for arg in std::env::args().skip(1) {
        let path = Path::new(&arg);
        let result = match import_chart_with_assets(
            path,
            BmsRandomSource::Seed(Some(0)),
            AssetLookup::Declared,
        ) {
            Ok(result) => result,
            Err(error) => {
                eprintln!("{arg}: {error}");
                continue;
            }
        };
        let chart = result.chart;
        let mut notes = Vec::new();
        for lane_notes in &chart.lane_notes {
            for note in lane_notes {
                let kind = match note.kind {
                    NoteKind::Tap => 0,
                    NoteKind::LongStart => 1,
                    NoteKind::LongEnd => 2,
                    NoteKind::Mine => 3,
                    _ => continue,
                };
                notes.push((note.time.0, note.lane.index(), kind));
            }
        }
        notes.sort_unstable();
        let mut line = String::new();
        let file = serde_json::to_string(&arg).unwrap_or_default();
        let _ = write!(
            line,
            "{{\"file\":{file},\"mode\":\"{:?}\",\"end_ms\":{:.3},\"bars\":[",
            chart.metadata.key_mode,
            chart.end_time.0 as f64 / 1000.0
        );
        for (index, bar) in chart.bar_lines.iter().enumerate() {
            if index > 0 {
                line.push(',');
            }
            let _ = write!(line, "{:.3}", bar.time.0 as f64 / 1000.0);
        }
        line.push_str("],\"notes\":[");
        for (index, (time, lane, kind)) in notes.iter().enumerate() {
            if index > 0 {
                line.push(',');
            }
            let _ = write!(line, "[{:.3},{lane},{kind}]", *time as f64 / 1000.0);
        }
        line.push_str("]}\n");
        let _ = out.write_all(line.as_bytes());
    }
}
