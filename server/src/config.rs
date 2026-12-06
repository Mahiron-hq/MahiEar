use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use jiff::civil::Time;
use jiff::tz::TimeZone;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{name}: {reason}")]
    Invalid { name: &'static str, reason: String },
}

#[derive(Clone)]
pub struct Telegram {
    pub token: String,
    pub chat_id: i64,
    pub api_base: String,
    pub proxy: Option<String>,
}

impl std::fmt::Debug for Telegram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Telegram")
            .field("token", &"<redacted>")
            .field("chat_id", &self.chat_id)
            .field("api_base", &self.api_base)
            .field("proxy", &self.proxy.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

#[derive(Clone)]
pub struct AccessBot {
    pub token: String,
    pub admin_id: i64,
    pub api_base: String,
    pub proxy: Option<String>,
}

impl std::fmt::Debug for AccessBot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccessBot")
            .field("token", &"<redacted>")
            .field("admin_id", &self.admin_id)
            .field("api_base", &self.api_base)
            .field("proxy", &self.proxy.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub listen: SocketAddr,
    pub library_dir: PathBuf,
    pub data_dir: PathBuf,
    pub web_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub public_url: Option<String>,
    pub scan_interval: Duration,
    pub telegram: Option<Telegram>,
    pub access_bot: Option<AccessBot>,
    pub report_time: Time,
    pub timezone: TimeZone,
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let var = |name: &str| {
            get(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };
        let path = |name: &'static str, default: &str| {
            PathBuf::from(var(name).unwrap_or_else(|| default.to_owned()))
        };

        let listen = match var("MAHIEAR_LISTEN") {
            Some(v) => v.parse().map_err(|e| invalid("MAHIEAR_LISTEN", e))?,
            None => SocketAddr::from(([127, 0, 0, 1], 8080)),
        };
        let data_dir = path("MAHIEAR_DATA_DIR", "data");
        let backup_dir = var("MAHIEAR_BACKUP_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("backups"));
        let scan_interval = match var("MAHIEAR_SCAN_SECONDS") {
            Some(v) => {
                let secs: u64 = v.parse().map_err(|e| invalid("MAHIEAR_SCAN_SECONDS", e))?;
                if secs == 0 {
                    return Err(invalid("MAHIEAR_SCAN_SECONDS", "must be positive"));
                }
                Duration::from_secs(secs)
            }
            None => Duration::from_secs(10),
        };

        let admin_id = match var("MAHIEAR_ADMIN_CHAT_ID") {
            Some(v) => Some(
                v.parse::<i64>()
                    .map_err(|e| invalid("MAHIEAR_ADMIN_CHAT_ID", e))?,
            ),
            None => None,
        };
        let api_base =
            var("MAHIEAR_TELEGRAM_API").unwrap_or_else(|| "https://api.telegram.org".to_owned());
        let telegram = match (var("MAHIEAR_TELEGRAM_TOKEN"), admin_id) {
            (Some(token), Some(chat_id)) => Some(Telegram {
                token,
                chat_id,
                api_base: api_base.clone(),
                proxy: var("MAHIEAR_TELEGRAM_PROXY"),
            }),
            (Some(_), None) => {
                return Err(invalid(
                    "MAHIEAR_TELEGRAM_TOKEN",
                    "token and MAHIEAR_ADMIN_CHAT_ID must be set together",
                ));
            }
            (None, _) => None,
        };
        let access_bot = match (var("MAHIEAR_ACCESS_BOT_TOKEN"), admin_id) {
            (Some(token), Some(admin_id)) => {
                if !token.contains(':') || token.chars().any(char::is_whitespace) {
                    return Err(invalid("MAHIEAR_ACCESS_BOT_TOKEN", "not a bot token"));
                }
                Some(AccessBot {
                    token,
                    admin_id,
                    api_base,
                    proxy: var("MAHIEAR_TELEGRAM_PROXY"),
                })
            }
            (Some(_), None) => {
                return Err(invalid(
                    "MAHIEAR_ACCESS_BOT_TOKEN",
                    "needs MAHIEAR_ADMIN_CHAT_ID",
                ));
            }
            (None, _) => None,
        };

        let report_time = match var("MAHIEAR_REPORT_TIME") {
            Some(v) => v.parse().map_err(|e| invalid("MAHIEAR_REPORT_TIME", e))?,
            None => Time::constant(21, 0, 0, 0),
        };
        let timezone = match var("MAHIEAR_TIMEZONE") {
            Some(v) => TimeZone::get(&v).map_err(|e| invalid("MAHIEAR_TIMEZONE", e))?,
            None => TimeZone::get("Europe/Moscow").map_err(|e| invalid("MAHIEAR_TIMEZONE", e))?,
        };

        Ok(Self {
            listen,
            library_dir: path("MAHIEAR_LIBRARY_DIR", "library"),
            web_dir: path("MAHIEAR_WEB_DIR", "web"),
            ffmpeg: path("MAHIEAR_FFMPEG", "ffmpeg"),
            ffprobe: path("MAHIEAR_FFPROBE", "ffprobe"),
            public_url: match var("MAHIEAR_PUBLIC_URL") {
                Some(u) if u.starts_with("https://") || u.starts_with("http://") => {
                    Some(u.trim_end_matches('/').to_owned())
                }
                Some(_) => return Err(invalid("MAHIEAR_PUBLIC_URL", "must start with https://")),
                None => None,
            },
            data_dir,
            backup_dir,
            scan_interval,
            telegram,
            access_bot,
            report_time,
            timezone,
        })
    }
}

fn invalid(name: &'static str, reason: impl std::fmt::Display) -> ConfigError {
    ConfigError::Invalid {
        name,
        reason: reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn load(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect();
        Config::from_lookup(|k| map.get(k).cloned())
    }

    #[test]
    fn defaults_without_telegram() {
        let cfg = load(&[]).expect("defaults are valid");
        assert!(cfg.telegram.is_none());
        assert_eq!(cfg.report_time, Time::constant(21, 0, 0, 0));
        assert!(cfg.listen.ip().is_loopback());
    }

    #[test]
    fn telegram_requires_both_values() {
        assert!(load(&[("MAHIEAR_TELEGRAM_TOKEN", "x")]).is_err());
        let cfg = load(&[
            ("MAHIEAR_TELEGRAM_TOKEN", "x"),
            ("MAHIEAR_ADMIN_CHAT_ID", "42"),
        ])
        .expect("valid");
        assert_eq!(cfg.telegram.expect("set").chat_id, 42);
    }

    #[test]
    fn access_bot_needs_the_admin() {
        assert!(load(&[("MAHIEAR_ACCESS_BOT_TOKEN", "1:x")]).is_err());
        assert!(
            load(&[
                ("MAHIEAR_ACCESS_BOT_TOKEN", "nonsense"),
                ("MAHIEAR_ADMIN_CHAT_ID", "42")
            ])
            .is_err()
        );
        let cfg = load(&[
            ("MAHIEAR_ACCESS_BOT_TOKEN", "1:x"),
            ("MAHIEAR_ADMIN_CHAT_ID", "42"),
        ])
        .expect("valid");
        assert!(cfg.telegram.is_none());
        let bot = cfg.access_bot.expect("set");
        assert_eq!(bot.admin_id, 42);
        assert!(!format!("{bot:?}").contains("1:x"));
    }

    #[test]
    fn rejects_bad_values() {
        assert!(load(&[("MAHIEAR_REPORT_TIME", "25:00")]).is_err());
        assert!(load(&[("MAHIEAR_TIMEZONE", "Mars/Base")]).is_err());
        assert!(load(&[("MAHIEAR_SCAN_SECONDS", "0")]).is_err());
    }
}
