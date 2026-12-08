/* Copyright (C) 2026 Admix Pty. Ltd.
SPDX-License-Identifier: MIT OR Apache-2.0 */

fn main() {
    println!("hello from x86_64-pc-windows-msvc");
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::process;

    #[test]
    fn args_and_fs() {
        let exe = env::args().next().expect("argv[0]");
        assert!(exe.ends_with(".exe"), "argv[0] = {exe}");

        let dir = env::temp_dir().join(format!("hello-unittest-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("roundtrip.txt");
        fs::write(&file, "windows").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "windows");
        fs::remove_dir_all(&dir).unwrap();
        assert!(!dir.exists());
    }
}
