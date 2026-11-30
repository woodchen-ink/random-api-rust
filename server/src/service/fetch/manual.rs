//! 手动配置: `{"urls": [...]}` 或每行一个 URL (忽略空行与 `#` 注释)

use crate::model::ManualConfig;

pub fn parse(config: &str) -> Vec<String> {
    let config = config.trim();
    if let Ok(c) = serde_json::from_str::<ManualConfig>(config) {
        return c
            .urls
            .into_iter()
            .filter(|u| !u.trim().is_empty())
            .collect();
    }
    config
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_and_lines() {
        assert_eq!(parse(r#"{"urls":["a","","b"]}"#), vec!["a", "b"]);
        assert_eq!(parse("a\n\n# c\n  b  \n"), vec!["a", "b"]);
        assert!(parse("").is_empty());
    }
}
