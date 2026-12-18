//! `~/.ssh/config` 只读导入预览（contract v2.1 §6.2）。
//!
//! 这里只解析主机元数据：不读取私钥内容、不解析 `ProxyCommand` 的目标、
//! 不建立连接，也不接受调用方传入路径。所有文件读取都限制在 `~/.ssh` 内。

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use crate::types::hosts::{AuthKind, SshConfigWarning};

const MAX_INCLUDE_DEPTH: usize = 4;
const MAX_INCLUDE_FILES: usize = 16;

/// 解析后、尚未与数据库比对的一条候选。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportEntry {
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub username: Option<String>,
    pub auth_kind: AuthKind,
    pub key_path: Option<String>,
    pub source: String,
    pub line: u32,
    pub warnings: Vec<SshConfigWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedConfig {
    pub found: bool,
    pub path: String,
    pub entries: Vec<ImportEntry>,
    pub warnings: Vec<SshConfigWarning>,
}

#[derive(Debug, Clone)]
struct SourceLine {
    text: String,
    source: String,
    number: u32,
}

#[derive(Debug, Clone)]
struct Block {
    patterns: Vec<String>,
    options: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
struct Alias {
    name: String,
    source: String,
    line: u32,
}

enum ResolvedInclude {
    File(PathBuf),
    Skip(SshConfigWarning),
}

/// 读取固定路径 `~/.ssh/config`，并展开受限的 `Include`。
///
/// 文件不存在返回 `found: false`，不是错误；主文件读取失败返回 `Err`。
pub fn load(home: &Path, local_user: Option<&str>) -> Result<LoadedConfig, String> {
    let ssh_dir = home.join(".ssh");
    let path = ssh_dir.join("config");
    let display = display_path(&path, home);

    if !path.is_file() {
        return Ok(LoadedConfig {
            found: false,
            path: display,
            entries: Vec::new(),
            warnings: Vec::new(),
        });
    }

    let mut warnings = Vec::new();
    let mut files = 0usize;
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    collect(
        &path,
        home,
        &ssh_dir,
        0,
        &mut files,
        &mut seen,
        &mut lines,
        &mut warnings,
    )?;

    let (entries, mut parse_warnings) = parse_lines(&lines, home, &ssh_dir, local_user);
    warnings.append(&mut parse_warnings);

    Ok(LoadedConfig {
        found: true,
        path: display,
        entries,
        warnings,
    })
}

#[allow(clippy::too_many_arguments)]
fn collect(
    path: &Path,
    home: &Path,
    ssh_dir: &Path,
    depth: usize,
    files: &mut usize,
    seen: &mut HashSet<PathBuf>,
    lines: &mut Vec<SourceLine>,
    warnings: &mut Vec<SshConfigWarning>,
) -> Result<(), String> {
    if depth > MAX_INCLUDE_DEPTH {
        warnings.push(SshConfigWarning::IncludeDepthExceeded);
        return Ok(());
    }
    if *files >= MAX_INCLUDE_FILES {
        warnings.push(SshConfigWarning::IncludeLimitExceeded);
        return Ok(());
    }

    let canonical = std::fs::canonicalize(path).map_err(|_| "无法读取 SSH 配置。".to_string())?;
    // 循环 Include 直接跳过，不再重复展开。
    if !seen.insert(canonical) {
        return Ok(());
    }
    *files += 1;

    let text = std::fs::read_to_string(path).map_err(|_| "无法读取 SSH 配置。".to_string())?;
    let source = display_path(path, home);

    for (index, raw) in text.lines().enumerate() {
        let tokens = tokenize(raw);
        if tokens.is_empty() {
            continue;
        }
        if tokens[0].eq_ignore_ascii_case("include") {
            for token in &tokens[1..] {
                match resolve_include(token, home, ssh_dir) {
                    ResolvedInclude::File(included) => {
                        // 子文件失败只降级为警告，不能让整份预览不可用。
                        if collect(
                            &included,
                            home,
                            ssh_dir,
                            depth + 1,
                            files,
                            seen,
                            lines,
                            warnings,
                        )
                        .is_err()
                        {
                            warnings.push(SshConfigWarning::IncludeUnreadable);
                        }
                    }
                    ResolvedInclude::Skip(warning) => warnings.push(warning),
                }
            }
            continue;
        }
        lines.push(SourceLine {
            text: raw.to_string(),
            source: source.clone(),
            number: index as u32 + 1,
        });
    }

    Ok(())
}

fn resolve_include(token: &str, home: &Path, ssh_dir: &Path) -> ResolvedInclude {
    let token = token.trim();
    if token.is_empty() {
        return ResolvedInclude::Skip(SshConfigWarning::MalformedLine);
    }
    if token
        .chars()
        .any(|character| matches!(character, '*' | '?' | '['))
    {
        return ResolvedInclude::Skip(SshConfigWarning::IncludeUnsupportedPattern);
    }

    let candidate = if token == "~" {
        home.to_path_buf()
    } else if let Some(rest) = token.strip_prefix("~/") {
        join_slashes(home, rest)
    } else if token.starts_with('~') {
        // `~user` 需要查询系统账户；导入不展开，避免猜错目录。
        return ResolvedInclude::Skip(SshConfigWarning::IncludeUnsupportedPattern);
    } else {
        let path = Path::new(token);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            ssh_dir.join(path)
        }
    };

    let normalized = normalize(&candidate);
    let base = normalize(ssh_dir);
    if !path_within(&normalized, &base) {
        return ResolvedInclude::Skip(SshConfigWarning::IncludeOutsideSshDir);
    }
    if !normalized.is_file() {
        return ResolvedInclude::Skip(SshConfigWarning::IncludeNotFound);
    }

    let Ok(canonical) = std::fs::canonicalize(&normalized) else {
        return ResolvedInclude::Skip(SshConfigWarning::IncludeNotFound);
    };
    let canonical_base = std::fs::canonicalize(ssh_dir).unwrap_or(base);
    if !path_within(&canonical, &canonical_base) {
        // 符号链接指向 ~/.ssh 之外时同样拒绝。
        return ResolvedInclude::Skip(SshConfigWarning::IncludeOutsideSshDir);
    }

    ResolvedInclude::File(canonical)
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn path_within(child: &Path, base: &Path) -> bool {
    let parts = |path: &Path| -> Vec<String> {
        path.components()
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .collect()
    };
    let child = parts(child);
    let base = parts(base);
    if child.len() < base.len() {
        return false;
    }
    #[cfg(windows)]
    {
        child
            .iter()
            .zip(base.iter())
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
    }
    #[cfg(not(windows))]
    {
        child
            .iter()
            .zip(base.iter())
            .all(|(left, right)| left == right)
    }
}

fn display_path(path: &Path, home: &Path) -> String {
    // Include 解析后拿到的是 canonical path（Windows 带 `\\?\` 前缀），
    // 而主文件路径是用户目录原样拼接；两种都要能缩写成 `~/...`。
    let mut bases = vec![home.to_path_buf()];
    if let Ok(canonical) = std::fs::canonicalize(home) {
        if canonical != home {
            bases.push(canonical);
        }
    }
    for base in bases {
        if let Ok(rest) = path.strip_prefix(&base) {
            return format!("~/{}", rest.to_string_lossy().replace('\\', "/"));
        }
    }
    path.display().to_string()
}

/// 支持双引号与反斜杠转义的最小分词器。`#` 在引号外开始注释。
fn tokenize(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut characters = line.chars().peekable();

    while let Some(character) = characters.next() {
        match character {
            '#' if !quoted => break,
            '"' => quoted = !quoted,
            '\\' if quoted => {
                if let Some(next) = characters.next() {
                    current.push(next);
                }
            }
            character if character.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            character => current.push(character),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn split_key_value(tokens: &[String]) -> (String, Vec<String>) {
    let first = &tokens[0];
    if let Some((key, value)) = first.split_once('=') {
        let mut values = Vec::new();
        if !value.is_empty() {
            values.push(value.to_string());
        }
        values.extend(tokens[1..].iter().cloned());
        return (key.to_lowercase(), values);
    }
    (first.to_lowercase(), tokens[1..].to_vec())
}

fn parse_lines(
    lines: &[SourceLine],
    home: &Path,
    ssh_dir: &Path,
    local_user: Option<&str>,
) -> (Vec<ImportEntry>, Vec<SshConfigWarning>) {
    let mut blocks: Vec<Block> = Vec::new();
    let mut aliases: Vec<Alias> = Vec::new();
    let mut warnings = Vec::new();
    let mut current: Option<Block> = None;
    let mut in_match = false;
    let mut match_warned = false;
    let mut seen_aliases = HashSet::new();

    for line in lines {
        let tokens = tokenize(&line.text);
        if tokens.is_empty() {
            continue;
        }
        let (key, values) = split_key_value(&tokens);

        if key == "host" {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            in_match = false;
            if values.is_empty() {
                warnings.push(SshConfigWarning::MalformedLine);
                continue;
            }
            for pattern in &values {
                let name = pattern.trim();
                if name.is_empty()
                    || name.starts_with('!')
                    || name.contains('*')
                    || name.contains('?')
                    || name.contains('[')
                {
                    continue;
                }
                if seen_aliases.insert(name.to_lowercase()) {
                    aliases.push(Alias {
                        name: name.to_string(),
                        source: line.source.clone(),
                        line: line.number,
                    });
                }
            }
            current = Some(Block {
                patterns: values,
                options: Vec::new(),
            });
            continue;
        }

        if key == "match" {
            if let Some(block) = current.take() {
                blocks.push(block);
            }
            in_match = true;
            if !match_warned {
                warnings.push(SshConfigWarning::MatchIgnored);
                match_warned = true;
            }
            continue;
        }

        if in_match {
            continue;
        }

        if values.is_empty() {
            warnings.push(SshConfigWarning::MalformedLine);
            continue;
        }
        if !matches!(
            key.as_str(),
            "hostname" | "port" | "user" | "identityfile" | "proxyjump" | "proxycommand"
        ) {
            continue;
        }

        let block = current.get_or_insert_with(|| Block {
            patterns: vec!["*".to_string()],
            options: Vec::new(),
        });
        block.options.push((key, values[0].clone()));
    }

    if let Some(block) = current {
        blocks.push(block);
    }

    let entries = aliases
        .iter()
        .map(|alias| build_entry(alias, &blocks, home, ssh_dir, local_user))
        .collect();

    (entries, warnings)
}

fn build_entry(
    alias: &Alias,
    blocks: &[Block],
    home: &Path,
    ssh_dir: &Path,
    local_user: Option<&str>,
) -> ImportEntry {
    let mut warnings = Vec::new();

    let host = effective(blocks, &alias.name, "hostname")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(&alias.name)
        .to_string();

    let port = match effective(blocks, &alias.name, "port") {
        Some(value) => match value.trim().parse::<u16>() {
            Ok(port) if port > 0 => port,
            _ => {
                warnings.push(SshConfigWarning::MalformedLine);
                22
            }
        },
        None => 22,
    };

    let username = match effective(blocks, &alias.name, "user") {
        Some(value) if !value.trim().is_empty() => Some(value.trim().to_string()),
        _ => match local_user {
            Some(user) if !user.is_empty() => {
                warnings.push(SshConfigWarning::MissingUserDefaulted);
                Some(user.to_string())
            }
            _ => {
                warnings.push(SshConfigWarning::UserUnresolved);
                None
            }
        },
    };

    if effective(blocks, &alias.name, "proxyjump").is_some()
        || effective(blocks, &alias.name, "proxycommand").is_some()
    {
        warnings.push(SshConfigWarning::ProxyJumpUnsupported);
    }

    let identity_files = identity_files(blocks, &alias.name);
    if identity_files.len() > 1 {
        warnings.push(SshConfigWarning::MultipleIdentityFiles);
    }
    let key_path = identity_files
        .first()
        .filter(|value| !value.eq_ignore_ascii_case("none") && !value.trim().is_empty())
        .map(|value| expand_key_path(value, home, ssh_dir));

    let auth_kind = if key_path.is_some() {
        AuthKind::PrivateKey
    } else {
        AuthKind::Password
    };

    ImportEntry {
        alias: alias.name.clone(),
        host,
        port,
        username,
        auth_kind,
        key_path,
        source: alias.source.clone(),
        line: alias.line,
        warnings,
    }
}

fn effective<'a>(blocks: &'a [Block], alias: &str, key: &str) -> Option<&'a str> {
    for block in blocks {
        if !block_matches(block, alias) {
            continue;
        }
        if let Some((_, value)) = block.options.iter().find(|(name, _)| name == key) {
            return Some(value.as_str());
        }
    }
    None
}

fn identity_files<'a>(blocks: &'a [Block], alias: &str) -> Vec<&'a str> {
    let mut files = Vec::new();
    for block in blocks {
        if !block_matches(block, alias) {
            continue;
        }
        for (key, value) in &block.options {
            if key == "identityfile" {
                files.push(value.as_str());
            }
        }
    }
    files
}

fn block_matches(block: &Block, alias: &str) -> bool {
    let mut positive = false;
    for pattern in &block.patterns {
        let (negated, name) = match pattern.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, pattern.as_str()),
        };
        if wildcard_match(name, alias) {
            if negated {
                return false;
            }
            positive = true;
        }
    }
    positive
}

/// OpenSSH 的 `*` / `?` 匹配；字符类 `[...]` 不展开。
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let text: Vec<char> = text.to_lowercase().chars().collect();
    let mut table = vec![vec![false; text.len() + 1]; pattern.len() + 1];
    table[0][0] = true;

    for i in 1..=pattern.len() {
        if pattern[i - 1] == '*' {
            table[i][0] = table[i - 1][0];
        }
        for j in 1..=text.len() {
            table[i][j] = match pattern[i - 1] {
                '*' => table[i - 1][j] || table[i][j - 1],
                '?' => table[i - 1][j - 1],
                character => table[i - 1][j - 1] && character == text[j - 1],
            };
        }
    }

    table[pattern.len()][text.len()]
}

fn expand_key_path(value: &str, home: &Path, ssh_dir: &Path) -> String {
    let value = value.trim();
    if value == "~" {
        return home.display().to_string();
    }
    if let Some(rest) = value.strip_prefix("~/") {
        // 配置里的 `~` 路径总是用 `/` 分隔；在 Windows 上按组件拼接，
        // 避免把 `/` 原样留在路径字符串里。
        return join_slashes(home, rest).display().to_string();
    }
    let path = Path::new(value);
    if path.is_absolute() {
        path.display().to_string()
    } else {
        ssh_dir.join(path).display().to_string()
    }
}

fn join_slashes(base: &Path, rest: &str) -> PathBuf {
    let mut path = base.to_path_buf();
    for part in rest.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            part => path.push(part),
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        std::env::temp_dir().join("signet-ssh-config-home")
    }

    fn parse(text: &str, local_user: Option<&str>) -> (Vec<ImportEntry>, Vec<SshConfigWarning>) {
        let lines: Vec<SourceLine> = text
            .lines()
            .enumerate()
            .map(|(index, raw)| SourceLine {
                text: raw.to_string(),
                source: "~/.ssh/config".to_string(),
                number: index as u32 + 1,
            })
            .collect();
        parse_lines(&lines, &home(), &home().join(".ssh"), local_user)
    }

    fn temp_home(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("signet-ssh-config-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(directory.join(".ssh")).unwrap();
        directory
    }

    #[test]
    fn parses_host_options_and_expands_key_paths() {
        let (entries, warnings) = parse(
            "\
Host web
  HostName 10.0.0.5
  User deploy
  Port 2222
  IdentityFile ~/.ssh/id_web
",
            Some("tester"),
        );

        assert!(warnings.is_empty());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].alias, "web");
        assert_eq!(entries[0].host, "10.0.0.5");
        assert_eq!(entries[0].port, 2222);
        assert_eq!(entries[0].username.as_deref(), Some("deploy"));
        assert_eq!(entries[0].auth_kind, AuthKind::PrivateKey);
        assert_eq!(
            entries[0].key_path.as_deref(),
            Some(
                home()
                    .join(".ssh")
                    .join("id_web")
                    .to_string_lossy()
                    .as_ref()
            )
        );
    }

    #[test]
    fn wildcard_blocks_apply_defaults_without_becoming_entries() {
        let (entries, warnings) = parse(
            "\
Host *.example
  User ops
  Port 2022

Host web.example
",
            Some("tester"),
        );

        assert!(warnings.is_empty());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].alias, "web.example");
        assert_eq!(entries[0].username.as_deref(), Some("ops"));
        assert_eq!(entries[0].port, 2022);
        assert_eq!(entries[0].auth_kind, AuthKind::Password);
    }

    #[test]
    fn one_host_line_can_define_multiple_aliases() {
        let (entries, _) = parse(
            "\
Host a b
  HostName 1.2.3.4
  User tester
",
            Some("tester"),
        );

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].alias, "a");
        assert_eq!(entries[1].alias, "b");
        assert_eq!(entries[0].host, "1.2.3.4");
    }

    #[test]
    fn missing_user_falls_back_to_the_local_account_or_warns() {
        let (entries, _) = parse("Host web\n", Some("local-user"));
        assert_eq!(entries[0].username.as_deref(), Some("local-user"));
        assert!(entries[0]
            .warnings
            .contains(&SshConfigWarning::MissingUserDefaulted));

        let (entries, _) = parse("Host web\n", None);
        assert_eq!(entries[0].username, None);
        assert!(entries[0]
            .warnings
            .contains(&SshConfigWarning::UserUnresolved));
    }

    #[test]
    fn match_blocks_are_reported_and_ignored() {
        let (entries, warnings) = parse(
            "\
Host web
  User first
Match host web
  User second
Host db
  User third
",
            Some("tester"),
        );

        assert!(warnings.contains(&SshConfigWarning::MatchIgnored));
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].username.as_deref(), Some("first"));
        assert_eq!(entries[1].username.as_deref(), Some("third"));
    }

    #[test]
    fn multiple_identity_files_use_the_first_and_warn() {
        let (entries, _warnings) = parse(
            "\
Host web
  IdentityFile ~/.ssh/first
  IdentityFile ~/.ssh/second
",
            Some("tester"),
        );

        assert_eq!(entries.len(), 1);
        assert!(entries[0]
            .warnings
            .contains(&SshConfigWarning::MultipleIdentityFiles));
        assert!(entries[0]
            .key_path
            .as_deref()
            .is_some_and(|path| path.ends_with("first")));
    }

    #[test]
    fn invalid_port_is_reported_and_defaults_to_22() {
        let (entries, warnings) = parse("Host web\n  Port not-a-port\n", Some("tester"));

        assert!(entries[0]
            .warnings
            .contains(&SshConfigWarning::MalformedLine));
        assert_eq!(entries[0].port, 22);
        assert!(warnings.is_empty());
    }

    #[test]
    fn proxy_jump_is_reported_as_unsupported() {
        let (entries, _) = parse("Host web\n  ProxyJump bastion\n", Some("tester"));

        assert!(entries[0]
            .warnings
            .contains(&SshConfigWarning::ProxyJumpUnsupported));
    }

    #[test]
    fn missing_config_is_an_empty_preview_not_an_error() {
        let directory = temp_home("missing");
        let loaded = load(&directory, Some("tester")).unwrap();

        assert!(!loaded.found);
        assert!(loaded.entries.is_empty());
        assert_eq!(loaded.path, "~/.ssh/config");

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn includes_inside_ssh_dir_are_loaded_in_order() {
        let directory = temp_home("include");
        let config = directory.join(".ssh").join("config");
        let extra_dir = directory.join(".ssh").join("config.d");
        std::fs::create_dir_all(&extra_dir).unwrap();
        std::fs::write(
            &config,
            "Include config.d/extra\nHost main\n  HostName main.example\n",
        )
        .unwrap();
        std::fs::write(
            extra_dir.join("extra"),
            "Host extra\n  HostName extra.example\n",
        )
        .unwrap();

        let loaded = load(&directory, Some("tester")).unwrap();

        assert!(loaded.found);
        assert_eq!(loaded.entries.len(), 2);
        assert_eq!(loaded.entries[0].alias, "extra");
        assert_eq!(loaded.entries[0].source, "~/.ssh/config.d/extra");
        assert_eq!(loaded.entries[1].alias, "main");
        assert!(loaded.warnings.is_empty());

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn includes_outside_ssh_dir_are_skipped() {
        let directory = temp_home("outside");
        let config = directory.join(".ssh").join("config");
        std::fs::write(&config, "Include ../../outside\nHost main\n").unwrap();

        let loaded = load(&directory, Some("tester")).unwrap();

        assert_eq!(loaded.entries.len(), 1);
        assert!(loaded
            .warnings
            .contains(&SshConfigWarning::IncludeOutsideSshDir));

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn wildcard_includes_are_not_expanded() {
        let directory = temp_home("wildcard");
        let config = directory.join(".ssh").join("config");
        std::fs::create_dir_all(directory.join(".ssh").join("config.d")).unwrap();
        std::fs::write(&config, "Include config.d/*\nHost main\n").unwrap();

        let loaded = load(&directory, Some("tester")).unwrap();

        assert_eq!(loaded.entries.len(), 1);
        assert!(loaded
            .warnings
            .contains(&SshConfigWarning::IncludeUnsupportedPattern));

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn missing_include_is_reported_without_failing_the_preview() {
        let directory = temp_home("missing-include");
        let config = directory.join(".ssh").join("config");
        std::fs::write(&config, "Include does-not-exist\nHost main\n").unwrap();

        let loaded = load(&directory, Some("tester")).unwrap();

        assert_eq!(loaded.entries.len(), 1);
        assert!(loaded.warnings.contains(&SshConfigWarning::IncludeNotFound));

        let _ = std::fs::remove_dir_all(directory);
    }
}
