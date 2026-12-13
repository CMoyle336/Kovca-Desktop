//! Command-line options.

use std::path::PathBuf;

use demo_store::DemoOrg;

pub const USAGE: &str = "\
Usage: crm-desktop [OPTIONS]

Options:
  --demo-org <alpha|beta>  Demo organization to open (default: alpha)
  --reset-demo             Delete demo data and saved layouts, then reseed
  --data-dir <PATH>        Store data here instead of the user data directory
  --no-notifications       Don't announce due tasks with desktop notifications
  --automation <FILE>      Replay a scripted input sequence (testing aid)
  -h, --help               Show this help";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cli {
    pub org: DemoOrg,
    pub reset_demo: bool,
    pub data_dir: Option<PathBuf>,
    pub no_notifications: bool,
    pub automation: Option<PathBuf>,
    pub help: bool,
}

impl Default for Cli {
    fn default() -> Self {
        Self {
            org: DemoOrg::Alpha,
            reset_demo: false,
            data_dir: None,
            no_notifications: false,
            automation: None,
            help: false,
        }
    }
}

impl Cli {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut cli = Cli::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let (flag, inline) = match arg.split_once('=') {
                Some((flag, value)) if flag.starts_with("--") => {
                    (flag.to_owned(), Some(value.to_owned()))
                }
                _ => (arg.clone(), None),
            };
            let mut value = |name: &str| {
                inline
                    .clone()
                    .or_else(|| args.next())
                    .ok_or_else(|| format!("{name} needs a value"))
            };
            match flag.as_str() {
                "--demo-org" => {
                    let org = value("--demo-org")?;
                    cli.org = DemoOrg::parse(&org)
                        .ok_or_else(|| format!("unknown demo org “{org}”; use alpha or beta"))?;
                }
                "--reset-demo" => cli.reset_demo = true,
                "--data-dir" => cli.data_dir = Some(PathBuf::from(value("--data-dir")?)),
                "--no-notifications" => cli.no_notifications = true,
                "--automation" => cli.automation = Some(PathBuf::from(value("--automation")?)),
                "-h" | "--help" => cli.help = true,
                other => return Err(format!("unknown option “{other}”")),
            }
        }
        Ok(cli)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, String> {
        Cli::parse(args.iter().map(|a| a.to_string()))
    }

    #[test]
    fn defaults_to_alpha() {
        assert_eq!(parse(&[]).unwrap(), Cli::default());
    }

    #[test]
    fn parses_every_option() {
        let cli = parse(&[
            "--demo-org",
            "beta",
            "--reset-demo",
            "--data-dir=C:/tmp/crm",
            "--no-notifications",
        ])
        .unwrap();
        assert_eq!(cli.org, DemoOrg::Beta);
        assert!(cli.reset_demo && cli.no_notifications);
        assert_eq!(cli.data_dir, Some(PathBuf::from("C:/tmp/crm")));
    }

    #[test]
    fn rejects_unknown_input() {
        assert!(
            parse(&["--demo-org", "gamma"])
                .unwrap_err()
                .contains("gamma")
        );
        assert!(parse(&["--demo-org"]).is_err());
        assert!(parse(&["--colour"]).is_err());
    }
}
