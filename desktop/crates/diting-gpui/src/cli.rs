//! 命令行参数解析：`--mock`、`--mock-interval <N>`、`--data-dir <PATH>`。

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliArgs {
    pub mock: bool,
    pub mock_interval: u64,
    pub data_dir: Option<PathBuf>,
}

impl Default for CliArgs {
    fn default() -> Self {
        Self {
            mock: false,
            mock_interval: 10,
            data_dir: None,
        }
    }
}

pub fn parse_cli_args<I, S>(args: I) -> CliArgs
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut parsed = CliArgs::default();
    let mut iter = args.into_iter().skip(1);

    while let Some(arg) = iter.next() {
        let s = arg.as_ref();
        if s == "--mock" {
            parsed.mock = true;
        } else if s == "--mock-interval" {
            if let Some(val) = iter.next() {
                if let Ok(n) = val.as_ref().trim().parse::<u64>() {
                    parsed.mock_interval = n.max(1);
                }
            }
        } else if let Some(val) = s.strip_prefix("--mock-interval=") {
            if let Ok(n) = val.trim().parse::<u64>() {
                parsed.mock_interval = n.max(1);
            }
        } else if s == "--data-dir" {
            if let Some(val) = iter.next() {
                let v = val.as_ref().trim();
                if !v.is_empty() {
                    parsed.data_dir = Some(PathBuf::from(v));
                }
            }
        } else if let Some(val) = s.strip_prefix("--data-dir=") {
            let v = val.trim();
            if !v.is_empty() {
                parsed.data_dir = Some(PathBuf::from(v));
            }
        }
    }

    parsed
}
