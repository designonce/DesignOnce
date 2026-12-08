/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

fn main() {
    println!("hello from macOS");
}

#[cfg(test)]
mod tests {
    #[test]
    fn filesystem_and_threads() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("darling-smoke-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let path = dir.join("roundtrip.txt");
        std::fs::write(&path, "macOS")?;
        let contents = std::thread::spawn(move || std::fs::read_to_string(path))
            .join()
            .expect("reader thread")?;
        assert_eq!(contents, "macOS");
        std::fs::remove_dir_all(dir)
    }
}
