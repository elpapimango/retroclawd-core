//! A saved run to compare later ones against: one line a row, `core<TAB>variant<TAB>program<TAB>mips`.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

/// `(core, variant, program)` to million instructions per second.
pub type Rows = BTreeMap<(String, String, String), f64>;

/// Writes the rows, making the folder if needed.
///
/// # Errors
/// The folder or the file cannot be written.
pub fn save(path: &Path, rows: &Rows) -> std::io::Result<()> {
    let mut text = String::new();
    for ((core, variant, program), mips) in rows {
        let _ = writeln!(text, "{core}\t{variant}\t{program}\t{mips}");
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, text)
}

/// Reads a saved run.
///
/// # Errors
/// Names the file, and the line when one cannot be understood.
pub fn load(path: &Path) -> Result<Rows, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut rows = Rows::new();
    for (i, line) in text.lines().enumerate() {
        let bad = || {
            format!(
                "{}: line {} is not a baseline row: {line:?}",
                path.display(),
                i + 1
            )
        };
        let [core, variant, program, mips] = line.split('\t').collect::<Vec<_>>()[..] else {
            return Err(bad());
        };
        let mips: f64 = mips.parse().map_err(|_| bad())?;
        if !(mips.is_finite() && mips > 0.0) {
            return Err(bad());
        }
        rows.insert((core.into(), variant.into(), program.into()), mips);
    }
    Ok(rows)
}

/// How much faster (positive) or slower `new` is than `old`.
#[must_use]
pub fn change_percent(old: f64, new: f64) -> f64 {
    (new - old) / old * 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("cpu-bench-{}-{name}", std::process::id()))
    }

    fn key(core: &str, variant: &str, program: &str) -> (String, String, String) {
        (core.into(), variant.into(), program.into())
    }

    #[test]
    fn a_saved_baseline_loads_back() {
        let rows = Rows::from([
            (key("z80", "", "alu"), 104.5),
            (key("m68k", "68020 timing", "mixed"), 26.25),
        ]);
        let path = scratch("round/trip.tsv");
        save(&path, &rows).unwrap();
        assert_eq!(load(&path).unwrap(), rows);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_bad_line_is_named() {
        let path = scratch("bad.tsv");
        std::fs::write(&path, "z80\t\talu\t100\nz80\t\tmemory\tfast\n").unwrap();
        let error = load(&path).unwrap_err();
        assert!(
            error.contains("bad.tsv") && error.contains("line 2"),
            "{error}"
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn change_is_in_percent() {
        assert!((change_percent(100.0, 110.0) - 10.0).abs() < 1e-9);
    }
}
