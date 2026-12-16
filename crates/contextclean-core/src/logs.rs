use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

use crate::config::CleanMode;
use crate::models::{NoiseSource, NoiseSourceKind, RemovedSection, RemovedSectionKind};

pub(crate) fn crush_logs(
    input: &str,
    mode: CleanMode,
    removed_sections: &mut Vec<RemovedSection>,
    noise_sources: &mut Vec<NoiseSource>,
) -> String {
    let without_noise = remove_install_noise(input, mode, removed_sections, noise_sources);
    let with_collapsed_stacks =
        collapse_duplicate_stack_frames(&without_noise, removed_sections, noise_sources);
    let with_repeated_lines =
        collapse_repeated_lines(&with_collapsed_stacks, removed_sections, noise_sources);
    collapse_repeated_chatter(&with_repeated_lines, removed_sections, noise_sources)
}

fn remove_install_noise(
    input: &str,
    mode: CleanMode,
    removed_sections: &mut Vec<RemovedSection>,
    noise_sources: &mut Vec<NoiseSource>,
) -> String {
    let mut kept = Vec::new();
    let mut removed = 0usize;
    let mut removed_tokens = 0usize;

    for line in input.lines() {
        if is_install_noise(line, mode) && !is_signal_line(line) {
            removed += 1;
            removed_tokens += estimate_tokens(line);
        } else {
            kept.push(line);
        }
    }

    if removed > 0 {
        removed_sections.push(RemovedSection {
            kind: RemovedSectionKind::LogNoise,
            label: "install/build noise".to_string(),
            tokens_removed: removed_tokens,
            count: removed,
        });
        noise_sources.push(NoiseSource {
            kind: NoiseSourceKind::LogNoise,
            label: "install/build noise".to_string(),
            tokens_removed: removed_tokens,
        });
    }

    kept.join("\n")
}

fn collapse_duplicate_stack_frames(
    input: &str,
    removed_sections: &mut Vec<RemovedSection>,
    noise_sources: &mut Vec<NoiseSource>,
) -> String {
    let mut output = Vec::new();
    let mut seen_frames = HashSet::new();
    let mut duplicate_count = 0usize;
    let mut removed_tokens = 0usize;

    let flush = |output: &mut Vec<String>,
                 seen_frames: &mut HashSet<String>,
                 duplicate_count: &mut usize,
                 removed_tokens: &mut usize| {
        if *duplicate_count > 0 {
            output.push(format!(
                "[Collapsed stack frames: {} duplicate frames removed]",
                *duplicate_count
            ));
        }
        seen_frames.clear();
        *duplicate_count = 0;
        *removed_tokens = 0;
    };

    let mut total_duplicates = 0usize;
    let mut total_removed_tokens = 0usize;
    for line in input.lines() {
        if is_stack_frame(line) {
            let normalized = normalize_stack_frame(line);
            if seen_frames.contains(&normalized) {
                duplicate_count += 1;
                total_duplicates += 1;
                removed_tokens += estimate_tokens(line);
                total_removed_tokens += estimate_tokens(line);
            } else {
                seen_frames.insert(normalized);
                output.push(line.to_string());
            }
        } else {
            flush(
                &mut output,
                &mut seen_frames,
                &mut duplicate_count,
                &mut removed_tokens,
            );
            output.push(line.to_string());
        }
    }
    flush(
        &mut output,
        &mut seen_frames,
        &mut duplicate_count,
        &mut removed_tokens,
    );

    if total_duplicates > 0 {
        removed_sections.push(RemovedSection {
            kind: RemovedSectionKind::StackFrame,
            label: "duplicate stack frames".to_string(),
            tokens_removed: total_removed_tokens,
            count: total_duplicates,
        });
        noise_sources.push(NoiseSource {
            kind: NoiseSourceKind::StackTrace,
            label: "duplicate stack frames".to_string(),
            tokens_removed: total_removed_tokens,
        });
    }

    output.join("\n")
}

fn collapse_repeated_lines(
    input: &str,
    removed_sections: &mut Vec<RemovedSection>,
    noise_sources: &mut Vec<NoiseSource>,
) -> String {
    let mut output = Vec::new();
    let mut current_line: Option<String> = None;
    let mut last_repeated_line: Option<String> = None;
    let mut current_key: Option<String> = None;
    let mut repeat_count = 0usize;
    let mut removed_tokens = 0usize;
    let mut group_count = 0usize;

    let flush = |output: &mut Vec<String>,
                 current_line: &mut Option<String>,
                 last_repeated_line: &mut Option<String>,
                 current_key: &mut Option<String>,
                 repeat_count: &mut usize,
                 removed_tokens: &mut usize,
                 group_count: &mut usize| {
        if let Some(line) = current_line.take() {
            if *repeat_count > 1 && !line.trim().is_empty() {
                *group_count += 1;
                let last = last_repeated_line.as_deref().unwrap_or(&line);
                output.push(format_repeated_summary(*repeat_count, &line, last));
            } else {
                output.push(line);
            }
        }
        *last_repeated_line = None;
        *current_key = None;
        *repeat_count = 0;
        *removed_tokens = 0;
    };

    let mut total_removed_tokens = 0usize;
    for line in input.lines() {
        let key = repetition_key(line);
        match (&current_key, &key) {
            (Some(previous), Some(next)) if previous == next => {
                repeat_count += 1;
                last_repeated_line = Some(line.to_string());
                removed_tokens += estimate_tokens(line);
                total_removed_tokens += estimate_tokens(line);
            }
            _ => {
                flush(
                    &mut output,
                    &mut current_line,
                    &mut last_repeated_line,
                    &mut current_key,
                    &mut repeat_count,
                    &mut removed_tokens,
                    &mut group_count,
                );
                current_line = Some(line.to_string());
                last_repeated_line = None;
                current_key = key;
                repeat_count = 1;
            }
        }
    }
    flush(
        &mut output,
        &mut current_line,
        &mut last_repeated_line,
        &mut current_key,
        &mut repeat_count,
        &mut removed_tokens,
        &mut group_count,
    );

    if group_count > 0 {
        removed_sections.push(RemovedSection {
            kind: RemovedSectionKind::DuplicateLine,
            label: "repeated log lines".to_string(),
            tokens_removed: total_removed_tokens,
            count: group_count,
        });
        noise_sources.push(NoiseSource {
            kind: NoiseSourceKind::Repetition,
            label: "repeated log lines".to_string(),
            tokens_removed: total_removed_tokens,
        });
    }

    output.join("\n")
}

fn repetition_key(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with("[Collapsed stack frames:") {
        return None;
    }

    let without_timestamp = timestamp_prefix_regex().replace(trimmed, "");
    let normalized = whitespace_regex()
        .replace_all(without_timestamp.trim(), " ")
        .to_ascii_lowercase();
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

fn format_repeated_summary(count: usize, first_line: &str, last_line: &str) -> String {
    let summary = summarize_repeated_line(first_line);
    match (
        timestamp_for_line(first_line),
        timestamp_for_line(last_line),
    ) {
        (Some(first), Some(last)) if first != last => {
            format!("[Repeated {count} times from {first} to {last}] {summary}")
        }
        _ => format!("[Repeated {count} times] {summary}"),
    }
}

fn summarize_repeated_line(line: &str) -> String {
    let without_timestamp = timestamp_prefix_regex().replace(line.trim(), "");
    let without_level = log_level_prefix_regex().replace(without_timestamp.trim(), "");
    cleanup_summary(without_level.trim())
}

fn timestamp_for_line(line: &str) -> Option<String> {
    timestamp_capture_regex()
        .captures(line)
        .and_then(|caps| caps.get(1).map(|m| m.as_str().to_string()))
}

fn cleanup_summary(input: &str) -> String {
    whitespace_regex()
        .replace_all(input, " ")
        .trim()
        .to_string()
}

fn is_stack_frame(line: &str) -> bool {
    js_stack_regex().is_match(line)
        || python_stack_regex().is_match(line)
        || java_stack_regex().is_match(line)
        || rust_stack_regex().is_match(line)
}

fn normalize_stack_frame(line: &str) -> String {
    whitespace_regex()
        .replace_all(line.trim(), " ")
        .to_ascii_lowercase()
}

fn is_install_noise(line: &str, mode: CleanMode) -> bool {
    let lower = normalize_noise_candidate(line);
    if lower.is_empty() {
        return false;
    }

    let standard_noise = npm_summary_regex().is_match(&lower)
        || lower.starts_with("npm notice")
        || npm_fetch_regex().is_match(&lower)
        || npm_deprecated_regex().is_match(&lower)
        || pnpm_progress_regex().is_match(&lower)
        || pnpm_summary_regex().is_match(&lower)
        || cargo_download_regex().is_match(&lower)
        || lower.starts_with("installing component ")
        || lower.starts_with("installing collected packages:")
        || lower.starts_with("successfully installed ")
        || lower.starts_with("resolving deltas:")
        || lower.starts_with("receiving objects:")
        || lower.starts_with("remote: counting objects:")
        || github_actions_group_regex().is_match(&lower)
        || pytest_collect_regex().is_match(&lower)
        || pytest_passed_progress_regex().is_match(&lower)
        || docker_buildx_noise_regex().is_match(&lower)
        || playwright_noise_regex().is_match(&lower);

    let aggressive_noise = standard_noise
        || cargo_compile_regex().is_match(&lower)
        || cargo_check_regex().is_match(&lower)
        || lower.starts_with("finished `dev` profile")
        || lower.starts_with("finished `test` profile")
        || lower.starts_with("finished `release` profile")
        || lower.starts_with("running unittests ")
        || lower.starts_with("running tests/");

    match mode {
        CleanMode::Light => false,
        CleanMode::Standard => standard_noise,
        CleanMode::Aggressive => aggressive_noise,
    }
}

fn normalize_noise_candidate(line: &str) -> String {
    let lower = line.trim().to_ascii_lowercase();
    let without_timestamp = timestamp_prefix_regex().replace(&lower, "");
    let without_bracket_prefix = bracket_prefix_regex().replace(without_timestamp.trim(), "");
    let without_level = log_level_prefix_regex().replace(without_bracket_prefix.trim(), "");
    without_level.trim().to_string()
}

fn digit_run_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"[0-9]+(?:\.[0-9]+)*").expect("valid regex"))
}

/// collapse_repeated_lines only fires on byte-identical consecutive lines, so a
/// run of e.g. 40 `Downloading pkg_1.whl`, `pkg_2.whl`, ... lines survives untouched.
/// This pass folds rows whose only difference is numeric (the shape of install and
/// progress chatter) into one summary. Line-equal runs are left alone: they are
/// already handled by collapse_repeated_lines and keep its summary text. Lines that
/// carry signal are never collapsed into a group.
fn collapse_repeated_chatter(
    input: &str,
    removed_sections: &mut Vec<RemovedSection>,
    noise_sources: &mut Vec<NoiseSource>,
) -> String {
    let mut output: Vec<String> = Vec::new();
    let mut group: Vec<&str> = Vec::new();
    let mut group_key: Option<String> = None;
    let mut group_tokens = 0usize;
    let mut group_count = 0usize;
    let mut total_removed_tokens = 0usize;

    fn flush(
        output: &mut Vec<String>,
        group: &mut Vec<&str>,
        group_key: &mut Option<String>,
        group_tokens: &mut usize,
        group_count: &mut usize,
        total_removed_tokens: &mut usize,
    ) {
        if group.len() > 1 {
            let first = group[0];
            let last = group[group.len() - 1];
            if group.iter().all(|line| *line == first) {
                // Byte-identical run: collapse_repeated_lines owns this shape, so
                // pass it through untouched to keep its established summary text.
                *group_tokens = 0;
                group_key.take();
                let kept: Vec<String> = group.iter().map(|l| l.to_string()).collect();
                output.extend(kept);
            } else {
                if timestamp_for_line(first).is_some() {
                    output.push(format_repeated_summary(group.len(), first, last));
                } else {
                    let sample = digit_run_regex().replace_all(group.last().unwrap().trim(), "#");
                    output.push(format!("[Repeated {} times] {}", group.len(), sample));
                }
                *group_count += 1;
                *total_removed_tokens += *group_tokens;
            }
        } else if let Some(line) = group.first() {
            output.push(line.to_string());
        }
        group.clear();
        *group_key = None;
        *group_tokens = 0;
    }

    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(
                &mut output,
                &mut group,
                &mut group_key,
                &mut group_tokens,
                &mut group_count,
                &mut total_removed_tokens,
            );
            output.push(line.to_string());
            continue;
        }
        let key = if is_signal_line(line) || is_stack_frame(line) {
            // Signal lines and stack frames must never enter a group: a frame's
            // line/column numbers are part of its identity, so folding two of them
            // would hide a distinct location.
            None
        } else {
            let normalized = normalize_noise_candidate(line);
            if normalized.is_empty() {
                None
            } else {
                Some(digit_run_regex().replace_all(&normalized, "#").to_string())
            }
        };
        match (&group_key, &key) {
            (Some(previous), Some(next)) if previous == next => {
                group_tokens += estimate_tokens(line);
                group.push(line);
            }
            _ => {
                flush(
                    &mut output,
                    &mut group,
                    &mut group_key,
                    &mut group_tokens,
                    &mut group_count,
                    &mut total_removed_tokens,
                );
                match key {
                    Some(k) => {
                        group_key = Some(k);
                        group_tokens = estimate_tokens(line);
                        group.push(line);
                    }
                    None => {
                        output.push(line.to_string());
                    }
                }
            }
        }
    }
    flush(
        &mut output,
        &mut group,
        &mut group_key,
        &mut group_tokens,
        &mut group_count,
        &mut total_removed_tokens,
    );

    if group_count > 0 {
        removed_sections.push(RemovedSection {
            kind: RemovedSectionKind::DuplicateLine,
            label: "pattern-repeated chatter lines".to_string(),
            tokens_removed: total_removed_tokens,
            count: group_count,
        });
        noise_sources.push(NoiseSource {
            kind: NoiseSourceKind::Repetition,
            label: "pattern-repeated chatter lines".to_string(),
            tokens_removed: total_removed_tokens,
        });
    }

    output.join("\n")
}

fn is_signal_line(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    lower.contains("error")
        || lower.contains("failed")
        || lower.contains("failure")
        || lower.contains("panic")
        || lower.contains("exception")
        || lower.contains("typeerror")
        || lower.contains("assertion")
        || lower.starts_with("fail ")
        || lower.starts_with("fail\t")
        || lower.starts_with("fail:")
        || lower.contains(" fail ")
        || lower.contains("test result:")
        || lower.contains("tests failed")
        || lower.contains("failures:")
        || lower.contains("failed tests")
        || lower.contains("final error summary")
}

fn estimate_tokens(input: &str) -> usize {
    if input.is_empty() {
        0
    } else {
        input.chars().count().div_ceil(4)
    }
}

fn timestamp_prefix_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*\[?(?:\d{4}-\d{2}-\d{2}[T ][0-9:.+-]+z?|\d{2}:\d{2}:\d{2}(?:\.\d+)?|[A-Z][a-z]{2}\s+\d{1,2}\s+\d{2}:\d{2}:\d{2})\]?\s+",
        )
        .expect("valid regex")
    })
}

fn timestamp_capture_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"(?i)^\s*\[?(\d{4}-\d{2}-\d{2}[T ][0-9:.+-]+z?|\d{2}:\d{2}:\d{2}(?:\.\d+)?|[A-Z][a-z]{2}\s+\d{1,2}\s+\d{2}:\d{2}:\d{2})\]?\s+",
        )
        .expect("valid regex")
    })
}

fn log_level_prefix_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"(?i)^(trace|debug|info|warn|warning|error|fatal)\s+").expect("valid regex")
    })
}

fn whitespace_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"\s+").expect("valid regex"))
}

fn js_stack_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^\s*at\s+.+(:\d+:\d+|\(.+:\d+:\d+\))").expect("valid regex"))
}

fn python_stack_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r#"^\s*File ".+", line \d+, in .+"#).expect("valid regex"))
}

fn java_stack_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^\s*at\s+[A-Za-z0-9_.$]+\(.*:\d+\)").expect("valid regex"))
}

fn rust_stack_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^\s*\d+:\s+.+::.+").expect("valid regex"))
}

fn npm_summary_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^(added|removed|changed|audited)\s+\d+\s+packages?(?:\s+in\s+.+)?$|^found\s+0\s+vulnerabilities$|^up to date in\s+")
            .expect("valid regex")
    })
}

fn npm_fetch_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^npm http fetch\s+").expect("valid regex"))
}

fn npm_deprecated_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^npm warn deprecated\s+").expect("valid regex"))
}

fn pnpm_progress_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"^(progress:\s+resolved|packages:\s+\+|already up to date|lockfile is up to date)",
        )
        .expect("valid regex")
    })
}

fn pnpm_summary_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^done in \d").expect("valid regex"))
}

fn cargo_download_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^download(?:ed|ing)\s+[a-z0-9_.-]+\s+v?\d").expect("valid regex")
    })
}

fn cargo_compile_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^compiling\s+[a-z0-9_.-]+\s+v?\d").expect("valid regex"))
}

fn cargo_check_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^checking\s+[a-z0-9_.-]+\s+v?\d").expect("valid regex"))
}

fn github_actions_group_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^(::group::|::endgroup::|##\[group\]|##\[endgroup\])").expect("valid regex")
    })
}

fn pytest_collect_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        // Covers the shapes pip prints on install (`Collecting pytest`, `Downloading
        // pkg-1.0.whl (123 kB)`, `Requirement already satisfied`), case-insensitively.
        // `collected N items` and `collecting ...` are pytest collection phases and
        // are treated as noise too; the snippet after collection is what carries the
        // failure.
        Regex::new(
            r"(?i)^(collecting [^:]+|.*downloading\s+[a-z0-9_.+-]+(?:\s+\([\d.]+ [kKmMgG]B\))?|requirement already satisfied:|collected \d+ items|collecting \.\.\.|=+ test session starts =+|=+ short test summary info =+$)",
        )
        .expect("valid regex")
    })
}

fn pytest_passed_progress_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"(?i)^(tests?/.*|.*::.*)\s+(passed|skipped|xpassed|xfailed)\s+\[\s*\d+%\]$")
            .expect("valid regex")
    })
}

fn docker_buildx_noise_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"^#\d+\s+(?:\[[^\]]+\]\s+)?(?:load |resolve |copy |cached|done|exporting |writing image|naming to )",
        )
        .expect("valid regex")
    })
}

fn playwright_noise_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r"^(running \d+ tests? using \d+ workers?|ok \d+ .* \(\d+(\.\d+)?s\)|\s+\d+ passed \()",
        )
        .expect("valid regex")
    })
}

fn bracket_prefix_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| Regex::new(r"^\[[^\]]{1,32}\]\s+").expect("valid regex"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crushes_repeated_timestamped_lines() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "2026-07-04T10:00:01Z warn Connection timeout to database\n2026-07-04T10:00:02Z warn Connection timeout to database\n2026-07-04T10:00:03Z warn Connection timeout to database\n2026-07-04T10:00:04Z error TypeError: Cannot read properties of undefined";

        let output = crush_logs(input, CleanMode::Standard, &mut removed, &mut noise);

        assert!(output.contains(
            "[Repeated 3 times from 2026-07-04T10:00:01Z to 2026-07-04T10:00:03Z] Connection timeout to database"
        ));
        assert!(output.contains("2026-07-04T10:00:04Z error TypeError"));
        assert!(!removed.is_empty());
    }

    #[test]
    fn collapses_duplicate_stack_frames_but_keeps_unique_failure() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "TypeError: Cannot read properties of undefined\n    at loadUser (/app/src/user.ts:42:13)\n    at main (/app/src/main.ts:8:1)\n    at loadUser (/app/src/user.ts:42:13)\n    at main (/app/src/main.ts:8:1)";

        let output = crush_logs(input, CleanMode::Standard, &mut removed, &mut noise);

        assert!(output.contains("TypeError: Cannot read properties of undefined"));
        assert!(output.contains("at loadUser"));
        assert!(output.contains("[Collapsed stack frames: 2 duplicate frames removed]"));
    }

    #[test]
    fn stack_frame_collapse_preserves_distinct_locations() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "TypeError: bad user\n    at validate (/app/src/user.ts:10:1)\n    at validate (/app/src/user.ts:20:1)\n    at validate (/app/src/user.ts:10:1)";

        let output = crush_logs(input, CleanMode::Standard, &mut removed, &mut noise);

        assert!(output.contains("at validate (/app/src/user.ts:10:1)"));
        assert!(output.contains("at validate (/app/src/user.ts:20:1)"));
        assert!(output.contains("[Collapsed stack frames: 1 duplicate frames removed]"));
    }

    #[test]
    fn collapses_bracketed_timestamp_repeats() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "[2026-07-04T10:00:01Z] warn queue reconnect\n[2026-07-04T10:00:02Z] warn queue reconnect\n[2026-07-04T10:00:03Z] warn queue reconnect\n[2026-07-04T10:00:04Z] error final failure";

        let output = crush_logs(input, CleanMode::Standard, &mut removed, &mut noise);

        assert!(output.contains(
            "[Repeated 3 times from 2026-07-04T10:00:01Z to 2026-07-04T10:00:03Z] queue reconnect"
        ));
        assert!(output.contains("[2026-07-04T10:00:04Z] error final failure"));
    }

    #[test]
    fn removes_safe_install_noise_without_dropping_failed_test_names() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "added 481 packages\nfound 0 vulnerabilities\nFAIL packages/api/user.test.ts\nExpected user id to exist";

        let output = crush_logs(input, CleanMode::Standard, &mut removed, &mut noise);

        assert!(!output.contains("added 481 packages"));
        assert!(output.contains("FAIL packages/api/user.test.ts"));
        assert!(output.contains("Expected user id to exist"));
    }

    #[test]
    fn removes_prefixed_install_summaries() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input =
            "2026-07-04T10:00:00Z info added 481 packages\n[build] Installing collected packages: attrs, click\nINFO found 0 vulnerabilities\nFAIL packages/api/user.test.ts";

        let output = crush_logs(input, CleanMode::Standard, &mut removed, &mut noise);

        assert!(!output.contains("added 481 packages"));
        assert!(!output.contains("Installing collected packages"));
        assert!(!output.contains("found 0 vulnerabilities"));
        assert!(output.contains("FAIL packages/api/user.test.ts"));
    }

    #[test]
    fn install_noise_rules_preserve_provenance_lines() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "running `cargo test -p api user_contract_test`\nRunning packages/api/user.test.ts\nChecking database migration 20260704_add_user_indexes\nFinished writing junit report to target/junit.xml\nDownloaded artifact: playwright-report.zip to /tmp/artifacts/playwright-report.zip\nInstalling pgvector 0.7.4 extension in database app";

        let output = crush_logs(input, CleanMode::Aggressive, &mut removed, &mut noise);

        assert!(output.contains("running `cargo test -p api user_contract_test`"));
        assert!(output.contains("Running packages/api/user.test.ts"));
        assert!(output.contains("Checking database migration"));
        assert!(output.contains("Finished writing junit report"));
        assert!(output.contains("Downloaded artifact: playwright-report.zip"));
        assert!(output.contains("Installing pgvector 0.7.4 extension"));
    }

    #[test]
    fn cache_domain_events_are_not_install_noise() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "INFO cache hit for: user permissions\nINFO cache restored user profile\nrestore cache consistency marker";

        let output = crush_logs(input, CleanMode::Standard, &mut removed, &mut noise);

        assert!(output.contains("cache hit for: user permissions"));
        assert!(output.contains("cache restored user profile"));
        assert!(output.contains("restore cache consistency marker"));
    }

    #[test]
    fn removes_pip_download_chatter_but_keeps_failures() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "\
Collecting pytest
Collecting pluggy
  Downloading pkg_1-1.0.0-py3-none-any.whl (1000 kB)
  Downloading pkg_2-1.0.0-py3-none-any.whl (1001 kB)
  Downloading pkg_3-1.0.0-py3-none-any.whl (1002 kB)
Requirement already satisfied: attrs in /usr/lib (1.2.3)
FAILED tests/test_user.py::test_load - TypeError: NoneType
1 failed, 1 passed in 1.2s";

        let output = crush_logs(input, CleanMode::Aggressive, &mut removed, &mut noise);

        assert!(!output.contains("Downloading pkg_"));
        assert!(!output.contains("Collecting pytest"));
        assert!(!output.contains("Requirement already satisfied"));
        assert!(output.contains("FAILED tests/test_user.py::test_load"));
        assert!(output.contains("1 failed, 1 passed"));
        assert!(removed
            .iter()
            .any(|section| section.label == "install/build noise"));
    }

    /// Even when no regex claims a chatter line, a run whose only difference is
    /// numeric is folded into one summary instead of being emitted in full.
    #[test]
    fn folds_numeric_pattern_runs_from_unmatched_chatter() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "\
download 1 of 3
download 2 of 3
download 3 of 3
FAILED tests/test_api.py::test_user
Error: boom";

        let output = crush_logs(input, CleanMode::Aggressive, &mut removed, &mut noise);

        assert!(!output.contains("download 2 of 3"));
        assert!(!output.contains("download 3 of 3"));
        assert!(output.contains("[Repeated 3 times]"));
        assert!(output.contains("FAILED tests/test_api.py::test_user"));
        assert!(output.contains("Error: boom"));
    }

    /// Closing guarantee: signal lines never enter a collapsed group, even inside
    /// a numeric run, so unique failures cannot disappear into a summary.
    #[test]
    fn numeric_runs_stop_at_signal_lines() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "\
download 1 of 3
download 2 of 3
Error: download 2 failed
download 4 of 3";

        let output = crush_logs(input, CleanMode::Aggressive, &mut removed, &mut noise);

        assert!(output.contains("Error: download 2 failed"));
        assert!(output.contains("download 4 of 3"));
    }

    #[test]
    fn removes_provider_specific_ci_noise_but_keeps_failures() {
        let mut removed = Vec::new();
        let mut noise = Vec::new();
        let input = "\
::group::npm install
npm http fetch GET 200 https://registry.npmjs.org/react 34ms
npm WARN deprecated left-pad@1.3.0: use String.padStart()
Progress: resolved 200, reused 199, downloaded 1, added 1
Packages: +42
Done in 2.3s
Downloaded serde v1.0.0
Compiling serde v1.0.0
collected 12 items
tests/test_api.py::test_health PASSED [  8%]
#1 [internal] load build definition from Dockerfile
#2 CACHED
#3 DONE 0.1s
Running 4 tests using 2 workers
ok 1 [chromium] › login.spec.ts:1:1 › loads login (1.0s)
FAIL packages/api/user.test.ts
tests/test_api.py::test_user FAILED [ 16%]
Error: UNIQUE_PROVIDER_FAILURE
Final error summary: provider test failed
";

        let output = crush_logs(input, CleanMode::Aggressive, &mut removed, &mut noise);

        assert!(!output.contains("npm http fetch"));
        assert!(!output.contains("npm WARN deprecated"));
        assert!(!output.contains("Progress: resolved"));
        assert!(!output.contains("Downloaded serde"));
        assert!(!output.contains("Compiling serde"));
        assert!(!output.contains("collected 12 items"));
        assert!(!output.contains("#1 [internal]"));
        assert!(!output.contains("Running 4 tests using 2 workers"));
        assert!(!output.contains("ok 1 [chromium]"));
        assert!(output.contains("FAIL packages/api/user.test.ts"));
        assert!(output.contains("tests/test_api.py::test_user FAILED"));
        assert!(output.contains("UNIQUE_PROVIDER_FAILURE"));
        assert!(output.contains("Final error summary: provider test failed"));
        assert!(removed
            .iter()
            .any(|section| section.label == "install/build noise"));
        assert!(noise
            .iter()
            .any(|source| source.label == "install/build noise"));
    }
}
