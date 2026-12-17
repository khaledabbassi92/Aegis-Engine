use chrono::Duration;
use zs_core::{CoreError, CoreResult};

#[derive(Debug, Clone)]
pub struct ParsedCommand {
    pub name: String,
    pub args: Vec<String>,
    pub dry_run: bool,
    pub confirm: bool,
    pub raw: String,
}

/// Tokenizes a command string supporting quotes, `--dry-run`, and `--confirm`.
pub fn parse_command_line(input: &str) -> CoreResult<ParsedCommand> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(CoreError::Validation("empty command".into()));
    }
    let without_slash = trimmed.strip_prefix('/').unwrap_or(trimmed);

    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut quote_char = '"';

    for ch in without_slash.chars() {
        if in_quotes {
            if ch == quote_char {
                in_quotes = false;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            in_quotes = true;
            quote_char = ch;
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if in_quotes {
        return Err(CoreError::Validation("unterminated quoted string".into()));
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    if tokens.is_empty() {
        return Err(CoreError::Validation("missing command name".into()));
    }

    let name = tokens[0].to_ascii_lowercase();
    let mut args = Vec::new();
    let mut dry_run = false;
    let mut confirm = false;

    for tok in tokens.into_iter().skip(1) {
        match tok.as_str() {
            "--dry-run" => dry_run = true,
            "--confirm" => confirm = true,
            _ => args.push(tok),
        }
    }

    Ok(ParsedCommand {
        name,
        args,
        dry_run,
        confirm,
        raw: trimmed.to_string(),
    })
}

/// Parses human durations such as `30s`, `15m`, `12h`, `7d`.
pub fn parse_duration_arg(input: &str) -> CoreResult<Duration> {
    let s = input.trim().to_ascii_lowercase();
    if s.len() < 2 {
        return Err(CoreError::Validation(format!("invalid duration `{input}`")));
    }
    let (num_part, unit) = s.split_at(s.len() - 1);
    let value: i64 = num_part
        .parse()
        .map_err(|_| CoreError::Validation(format!("invalid duration number `{input}`")))?;
    if value <= 0 {
        return Err(CoreError::Validation("duration must be positive".into()));
    }
    match unit {
        "s" => Ok(Duration::seconds(value)),
        "m" => Ok(Duration::minutes(value)),
        "h" => Ok(Duration::hours(value)),
        "d" => Ok(Duration::days(value)),
        _ => Err(CoreError::Validation(format!(
            "unsupported duration unit `{unit}` (use s, m, h, d)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_args_and_safety_flags() {
        let parsed =
            parse_command_line(r#"/ban RaiderX 7d "exploiting spawn zone" --dry-run --confirm"#)
                .unwrap();
        assert_eq!(parsed.name, "ban");
        assert_eq!(parsed.args, vec!["RaiderX", "7d", "exploiting spawn zone"]);
        assert!(parsed.dry_run);
        assert!(parsed.confirm);
    }

    #[test]
    fn parses_durations() {
        assert_eq!(parse_duration_arg("30m").unwrap(), Duration::minutes(30));
        assert_eq!(parse_duration_arg("7d").unwrap(), Duration::days(7));
        assert!(parse_duration_arg("0d").is_err());
    }
}
