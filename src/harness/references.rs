use std::path::{Path, PathBuf};
use std::process::Command;

use regex::Regex;

const MAX_REFERENCE_CHARS: usize = 20_000;
const MAX_DIR_ENTRIES: usize = 200;

pub async fn expand_references(input: &str) -> String {
    let refs = collect_reference_tokens(input);
    if refs.is_empty() {
        return input.to_string();
    }

    let mut sections = Vec::new();
    for token in refs {
        if token == "diff" {
            sections.push(expand_diff(None));
        } else if let Some(path) = token.strip_prefix("diff:") {
            sections.push(expand_diff(Some(path)));
        } else if token.starts_with("http://") || token.starts_with("https://") {
            sections.push(expand_url(&token).await);
        } else {
            sections.push(expand_path(&token));
        }
    }

    if sections.is_empty() {
        input.to_string()
    } else {
        format!(
            "{}\n\n## Referenced Context\n\n{}",
            input,
            sections.join("\n\n")
        )
    }
}

fn collect_reference_tokens(input: &str) -> Vec<String> {
    let re = Regex::new(r"(^|\s)@([^\s]+)").expect("reference regex is valid");
    let mut refs = Vec::new();
    for cap in re.captures_iter(input) {
        if let Some(m) = cap.get(2) {
            let token = trim_token(m.as_str());
            if !token.is_empty() && !refs.iter().any(|r| r == token) {
                refs.push(token.to_string());
            }
        }
    }
    refs
}

fn trim_token(token: &str) -> &str {
    token.trim_matches(|c: char| matches!(c, ',' | ';' | ')' | ']' | '}' | '"' | '\'' | '。' | '，'))
}

fn expand_path(token: &str) -> String {
    let path = resolve_path(token);
    if path.is_file() {
        expand_file(&path)
    } else if path.is_dir() {
        expand_dir(&path)
    } else {
        format!("### @{}\n路径不存在或无法访问。", token)
    }
}

fn expand_file(path: &Path) -> String {
    match std::fs::read_to_string(path) {
        Ok(content) => format!(
            "### @{}\n```text\n{}\n```",
            display_path(path),
            truncate(&content, MAX_REFERENCE_CHARS)
        ),
        Err(e) => format!("### @{}\n读取失败: {}", display_path(path), e),
    }
}

fn expand_dir(path: &Path) -> String {
    let mut entries = Vec::new();
    collect_dir_entries(path, path, &mut entries);
    if entries.is_empty() {
        return format!("### @{}\n目录为空或没有可展示文件。", display_path(path));
    }
    let truncated = entries.len() >= MAX_DIR_ENTRIES;
    let mut body = entries.into_iter().take(MAX_DIR_ENTRIES).collect::<Vec<_>>().join("\n");
    if truncated {
        body.push_str(&format!("\n...(已截断，最多显示 {} 项)", MAX_DIR_ENTRIES));
    }
    format!("### @{}\n```text\n{}\n```", display_path(path), body)
}

fn collect_dir_entries(root: &Path, path: &Path, out: &mut Vec<String>) {
    if out.len() >= MAX_DIR_ENTRIES {
        return;
    }

    let entries = match std::fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => return,
    };

    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort();

    for child in paths {
        if out.len() >= MAX_DIR_ENTRIES {
            break;
        }
        if should_skip(&child) {
            continue;
        }
        let rel = child.strip_prefix(root).unwrap_or(&child);
        if child.is_dir() {
            out.push(format!("{}/", rel.display()));
            collect_dir_entries(root, &child, out);
        } else if child.is_file() {
            let size = std::fs::metadata(&child).map(|m| m.len()).unwrap_or(0);
            out.push(format!("{} ({} bytes)", rel.display(), size));
        }
    }
}

fn should_skip(path: &Path) -> bool {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    matches!(
        name,
        ".git"
            | "target"
            | "node_modules"
            | ".venv"
            | "venv"
            | "__pycache__"
            | "dist"
            | "build"
            | ".next"
            | ".nuxt"
            | ".agent-rs"
    )
}

fn expand_diff(path: Option<&str>) -> String {
    let mut cmd = Command::new("git");
    cmd.arg("diff").arg("--");
    if let Some(path) = path {
        if !path.trim().is_empty() {
            cmd.arg(path);
        }
    }

    match cmd.output() {
        Ok(output) if output.status.success() => {
            let text = String::from_utf8_lossy(&output.stdout);
            let title = path.map(|p| format!("@diff:{}", p)).unwrap_or_else(|| "@diff".to_string());
            if text.trim().is_empty() {
                format!("### {}\n没有工作区 diff。", title)
            } else {
                format!("### {}\n```diff\n{}\n```", title, truncate(&text, MAX_REFERENCE_CHARS))
            }
        }
        Ok(output) => {
            let err = String::from_utf8_lossy(&output.stderr);
            format!("### @diff\n无法读取 git diff: {}", truncate(&err, 1_000))
        }
        Err(e) => format!("### @diff\n无法运行 git diff: {}", e),
    }
}

async fn expand_url(url: &str) -> String {
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
    {
        Ok(client) => client,
        Err(e) => return format!("### @{}\n创建 HTTP 客户端失败: {}", url, e),
    };

    match client.get(url).send().await {
        Ok(resp) => {
            let status = resp.status();
            match resp.text().await {
                Ok(text) => format!(
                    "### @{}\nHTTP {}\n```text\n{}\n```",
                    url,
                    status.as_u16(),
                    truncate(&strip_html(&text), MAX_REFERENCE_CHARS)
                ),
                Err(e) => format!("### @{}\n读取响应失败: {}", url, e),
            }
        }
        Err(e) => format!("### @{}\n请求失败: {}", url, e),
    }
}

fn strip_html(input: &str) -> String {
    let script_re = Regex::new(
        r"(?is)<script[^>]*>.*?</script>|<style[^>]*>.*?</style>|<noscript[^>]*>.*?</noscript>",
    )
    .expect("html regex");
    let tag_re = Regex::new(r"(?is)<[^>]+>").expect("tag regex");
    let without_scripts = script_re.replace_all(input, " ");
    let without_tags = tag_re.replace_all(&without_scripts, " ");
    without_tags
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn resolve_path(path: &str) -> PathBuf {
    let p = PathBuf::from(path);
    if p.is_absolute() {
        p
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    }
}

fn display_path(path: &Path) -> String {
    std::env::current_dir()
        .ok()
        .and_then(|cwd| path.strip_prefix(cwd).ok().map(|p| p.display().to_string()))
        .unwrap_or_else(|| path.display().to_string())
}

fn truncate(input: &str, max_chars: usize) -> String {
    if input.chars().count() <= max_chars {
        input.to_string()
    } else {
        let mut s: String = input.chars().take(max_chars).collect();
        s.push_str("\n...(已截断)");
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_reference_tokens_dedupes() {
        let refs = collect_reference_tokens("read @src/main.rs and @src/main.rs, plus @diff");
        assert_eq!(refs, vec!["src/main.rs", "diff"]);
    }

    #[test]
    fn strip_html_removes_tags() {
        let text = strip_html("<html><style>x</style><body>Hello <b>world</b></body></html>");
        assert_eq!(text, "Hello world");
    }
}
