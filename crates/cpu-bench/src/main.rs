use std::time::Duration;

fn main() -> Result<(), String> {
    for case in cpu_bench::cases() {
        let n = cpu_bench::calibrate(&case, Duration::from_millis(150));
        let s = cpu_bench::measure(&case, n, 5)?;
        println!("{:<28} {:>8.1} MIPS", case.name(), s.mips);
    }
    Ok(())
}
