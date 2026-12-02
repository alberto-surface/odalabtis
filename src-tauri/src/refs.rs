//! Recognising pull requests and Asana tasks in free text: what the user
//! pastes in the "new link" form, and the description of a main PR, where
//! the related PRs are mentioned.

use regex::Regex;
use serde::Serialize;
use std::fmt;
use std::sync::OnceLock;

/// More related PRs than this in one description is almost certainly a
/// changelog or a release PR, not a set of siblings.
pub const MAX_RELATED: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PrRef {
    pub owner: String,
    pub repo: String,
    pub number: i64,
}

impl PrRef {
    pub fn new(owner: &str, repo: &str, number: i64) -> Self {
        PrRef { owner: owner.to_string(), repo: repo.to_string(), number }
    }

    /// GitHub owner and repo names are case-insensitive.
    pub fn same_as(&self, o: &PrRef) -> bool {
        self.number == o.number
            && self.owner.eq_ignore_ascii_case(&o.owner)
            && self.repo.eq_ignore_ascii_case(&o.repo)
    }
}

impl PrRef {
    pub fn repo_ref(&self) -> RepoRef {
        RepoRef::new(&self.owner, &self.repo)
    }
}

impl fmt::Display for PrRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}#{}", self.owner, self.repo, self.number)
    }
}

fn url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"https?://(?:www\.)?github\.com/([A-Za-z0-9-]+)/([A-Za-z0-9._-]+)/pull/(\d+)")
            .unwrap()
    })
}

/// `owner/repo#123`. Rust's regex has no look-behind, so the character
/// before the owner is consumed by a group; it just must not be part of a
/// path or a word, or `foo/bar/baz#1` would match `bar/baz#1`.
fn short_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:^|[^A-Za-z0-9/._-])([A-Za-z0-9-]+)/([A-Za-z0-9._-]+)#(\d+)\b").unwrap()
    })
}

fn capture_ref(c: &regex::Captures) -> Option<PrRef> {
    Some(PrRef::new(&c[1], &c[2], c[3].parse().ok()?))
}

/// What the user types in the "PR" box: a URL or `owner/repo#123`.
pub fn parse_pr_input(s: &str) -> Option<PrRef> {
    let s = s.trim();
    if let Some(c) = url_re().captures(s) {
        return capture_ref(&c);
    }
    // The short form is accepted only as the whole input, not as a mention
    // somewhere inside a sentence.
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^([A-Za-z0-9-]+)/([A-Za-z0-9._-]+)#(\d+)$").unwrap()
    });
    capture_ref(&re.captures(s)?)
}

/// Every PR mentioned in a description, in order of appearance, without
/// duplicates. Plain `#123` (same repo) is deliberately not recognised: it
/// is just as often an issue, and the pulls endpoint would 404 on it.
pub fn find_pr_refs(text: &str) -> Vec<PrRef> {
    let mut found: Vec<(usize, PrRef)> = Vec::new();
    for c in url_re().captures_iter(text) {
        if let Some(r) = capture_ref(&c) {
            found.push((c.get(0).map_or(0, |m| m.start()), r));
        }
    }
    for c in short_re().captures_iter(text) {
        if let Some(r) = capture_ref(&c) {
            found.push((c.get(1).map_or(0, |m| m.start()), r));
        }
    }
    found.sort_by_key(|(pos, _)| *pos);

    let mut out: Vec<PrRef> = Vec::new();
    for (_, r) in found {
        if !out.iter().any(|o| o.same_as(&r)) {
            out.push(r);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoRef {
    pub owner: String,
    pub repo: String,
}

impl RepoRef {
    pub fn new(owner: &str, repo: &str) -> Self {
        RepoRef { owner: owner.to_string(), repo: repo.to_string() }
    }

    pub fn same_as(&self, o: &RepoRef) -> bool {
        self.owner.eq_ignore_ascii_case(&o.owner) && self.repo.eq_ignore_ascii_case(&o.repo)
    }
}

impl fmt::Display for RepoRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.repo)
    }
}

/// `owner/repo`, a GitHub repo URL (with or without `.git` or a trailing
/// path) or an SSH remote.
pub fn parse_repo_input(s: &str) -> Option<RepoRef> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"^(?:(?:https?://|ssh://git@)(?:www\.)?github\.com/|git@github\.com:)?([A-Za-z0-9-]+)/([A-Za-z0-9._-]+?)(?:\.git)?(?:/.*)?$",
        )
        .unwrap()
    });
    let c = re.captures(s.trim())?;
    Some(RepoRef::new(&c[1], &c[2]))
}

/// The GitHub repos a `.gitmodules` points to. Relative URLs (`../lib.git`)
/// are resolved against the main repo, as git does.
pub fn parse_gitmodules(text: &str, main: &RepoRef) -> Vec<RepoRef> {
    let mut out: Vec<RepoRef> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("url") else { continue };
        let Some(url) = rest.trim_start().strip_prefix('=') else { continue };
        let url = url.trim();

        let found = if url.starts_with("../") {
            let mut parts: Vec<&str> = vec![&main.owner, &main.repo];
            let mut tail = url;
            while let Some(t) = tail.strip_prefix("../") {
                parts.pop();
                tail = t;
            }
            let joined = format!("{}/{}", parts.join("/"), tail);
            parse_repo_input(joined.trim_start_matches('/'))
        } else if url.contains("github.com") {
            parse_repo_input(url)
        } else {
            None
        };

        if let Some(r) = found {
            if !r.same_as(main) && !out.iter().any(|o| o.same_as(&r)) {
                out.push(r);
            }
        }
    }
    out
}

fn asana_task_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"/task/(\d+)").unwrap())
}

fn asana_legacy_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"app\.asana\.com/0/[^/\s]+/(\d+)").unwrap())
}

/// A task gid from a bare number or from any of Asana's URL shapes:
/// `/0/<project>/<task>[/f]` (classic) and `/1/<ws>/project/<p>/task/<task>`.
pub fn parse_asana_task(s: &str) -> Option<String> {
    let s = s.trim();
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
        return Some(s.to_string());
    }
    if let Some(c) = asana_task_re().captures(s) {
        return Some(c[1].to_string());
    }
    asana_legacy_re().captures(s).map(|c| c[1].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pr_input_url_and_short_form() {
        assert_eq!(
            parse_pr_input("https://github.com/acme/api/pull/42/files"),
            Some(PrRef::new("acme", "api", 42))
        );
        assert_eq!(
            parse_pr_input("  acme/web.app#7 "),
            Some(PrRef::new("acme", "web.app", 7))
        );
        assert_eq!(parse_pr_input("see acme/api#7 please"), None);
        assert_eq!(parse_pr_input("see acme/api#7"), None);
        assert_eq!(parse_pr_input("https://github.com/acme/api/issues/42"), None);
        assert_eq!(parse_pr_input("#42"), None);
    }

    #[test]
    fn finds_related_refs_in_order_without_duplicates() {
        let body = "Depends on https://github.com/acme/api/pull/10\n\
                    - acme/web#3\n\
                    - ACME/API#10 (same as above)\n\
                    - closes #99\n\
                    see path/acme/web#4 and (acme/mobile#5)";
        assert_eq!(
            find_pr_refs(body),
            vec![
                PrRef::new("acme", "api", 10),
                PrRef::new("acme", "web", 3),
                PrRef::new("acme", "mobile", 5),
            ]
        );
    }

    #[test]
    fn asana_task_shapes() {
        assert_eq!(parse_asana_task("1209876543"), Some("1209876543".into()));
        assert_eq!(
            parse_asana_task("https://app.asana.com/0/1201234/1209876/f"),
            Some("1209876".into())
        );
        assert_eq!(
            parse_asana_task("https://app.asana.com/1/111/project/222/task/333?focus=true"),
            Some("333".into())
        );
        assert_eq!(parse_asana_task("fix login"), None);
        assert_eq!(parse_asana_task(""), None);
    }

    #[test]
    fn repo_input_shapes() {
        let r = RepoRef::new("acme", "my.app");
        assert_eq!(parse_repo_input("acme/my.app"), Some(r.clone()));
        assert_eq!(parse_repo_input("https://github.com/acme/my.app"), Some(r.clone()));
        assert_eq!(parse_repo_input("https://github.com/acme/my.app.git"), Some(r.clone()));
        assert_eq!(parse_repo_input("https://github.com/acme/my.app/pulls"), Some(r.clone()));
        assert_eq!(parse_repo_input("git@github.com:acme/my.app.git"), Some(r));
        assert_eq!(parse_repo_input("https://gitlab.com/acme/x"), None);
        assert_eq!(parse_repo_input("acme"), None);
    }

    #[test]
    fn gitmodules_urls() {
        let text = r#"
[submodule "lib"]
	path = lib
	url = https://github.com/acme/lib.git
[submodule "ui"]
	path = ui
	url = git@github.com:other/ui-kit.git
[submodule "rel"]
	url = ../shared.git
[submodule "rel2"]
	url = ../../partner/tools
[submodule "elsewhere"]
	url = https://gitlab.com/x/y.git
[submodule "dup"]
	url = https://github.com/ACME/lib
"#;
        let main = RepoRef::new("acme", "app");
        assert_eq!(
            parse_gitmodules(text, &main),
            vec![
                RepoRef::new("acme", "lib"),
                RepoRef::new("other", "ui-kit"),
                RepoRef::new("acme", "shared"),
                RepoRef::new("partner", "tools"),
            ]
        );
    }
}
