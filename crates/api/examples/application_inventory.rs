//! Project one non-personal inventory row per catalogue entry, using the
//! actual API classifier. See scripts/ai/application_inventory.sql.
use std::io::{BufRead, Write};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let mut count = 0;
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let row = api::inventory(serde_json::from_str(&line)?)?;
        serde_json::to_writer(&mut out, &row)?;
        writeln!(&mut out)?;
        count += 1;
    }
    if count == 0 {
        return Err("empty catalogue".into());
    }
    out.flush()?;
    Ok(())
}
