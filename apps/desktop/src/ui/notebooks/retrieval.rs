//! Deterministic line-indexed source chunking, BM25 retrieval, and citation grounding.

use std::collections::{HashMap, HashSet};

use super::model::{
    CitationRef, Notebook, NotebookSource, SourceChunk, StudioGeneratorKind,
    NOTEBOOK_CONTEXT_BUDGET_CHARS,
};

const CHUNK_TARGET_LINES: usize = 36;
const CHUNK_OVERLAP_LINES: usize = 6;
const CHUNK_MAX_CHARS: usize = 2_400;

/// Split raw source text into overlapping line-indexed chunks for retrieval & citations.
pub fn chunk_source_text(source_id: &str, text: &str) -> Vec<SourceChunk> {
    let normalized = text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    let mut start = 0usize;
    let mut idx = 0usize;

    while start < lines.len() {
        let mut end = start;
        let mut chars = 0usize;
        while end < lines.len() && (end - start) < CHUNK_TARGET_LINES {
            let line_len = lines[end].len() + 1;
            if end > start && chars + line_len > CHUNK_MAX_CHARS {
                break;
            }
            chars += line_len;
            end += 1;
        }
        if end == start {
            end = (start + 1).min(lines.len());
        }
        let slice = lines[start..end].join("\n");
        chunks.push(SourceChunk {
            chunk_id: format!("{source_id}_c{idx}"),
            source_id: source_id.to_string(),
            index: idx,
            start_line: start + 1,
            end_line: end,
            text: slice,
        });
        if end >= lines.len() {
            break;
        }
        let step = (end - start).saturating_sub(CHUNK_OVERLAP_LINES).max(1);
        start += step;
        idx += 1;
    }
    chunks
}

fn tokenize(text: &str) -> Vec<String> {
    text.split(|ch: char| !ch.is_alphanumeric() && ch != '_')
        .map(|tok| tok.trim().to_ascii_lowercase())
        .filter(|tok| tok.len() >= 2)
        .collect()
}

/// Ranked passage selected for a prompt together with its 1-based `[n]` citation metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundedContext {
    pub prompt: String,
    pub citations: Vec<CitationRef>,
}

struct RankedChunk<'a> {
    source: &'a NotebookSource,
    chunk: &'a SourceChunk,
    score: f64,
}

/// Score all chunks from `included` sources using BM25 + mild title/spread diversity.
pub fn retrieve_top_citations(
    notebook: &Notebook,
    query: &str,
    max_passages: usize,
    budget_chars: usize,
) -> Vec<CitationRef> {
    let active_sources: Vec<&NotebookSource> =
        notebook.sources.iter().filter(|s| s.included).collect();
    if active_sources.is_empty() {
        return Vec::new();
    }

    let mut all_chunks: Vec<(&NotebookSource, &SourceChunk)> = Vec::new();
    for src in &active_sources {
        for chunk in &src.chunks {
            all_chunks.push((*src, chunk));
        }
    }
    if all_chunks.is_empty() {
        return Vec::new();
    }

    let query_tokens: Vec<String> = tokenize(query);
    let n_docs = all_chunks.len() as f64;
    let doc_tokens: Vec<Vec<String>> = all_chunks
        .iter()
        .map(|(src, chunk)| {
            let mut toks = tokenize(&chunk.text);
            toks.extend(tokenize(&src.title));
            toks
        })
        .collect();
    let avg_dl = (doc_tokens.iter().map(|t| t.len()).sum::<usize>() as f64 / n_docs).max(1.0);

    let mut df: HashMap<&str, usize> = HashMap::new();
    for toks in &doc_tokens {
        let unique: HashSet<&str> = toks.iter().map(String::as_str).collect();
        for tok in unique {
            *df.entry(tok).or_insert(0) += 1;
        }
    }

    let k1 = 1.5;
    let b = 0.75;
    let mut ranked: Vec<RankedChunk<'_>> = all_chunks
        .iter()
        .enumerate()
        .map(|(ix, (src, chunk))| {
            let toks = &doc_tokens[ix];
            let dl = toks.len() as f64;
            let mut tf_map: HashMap<&str, usize> = HashMap::new();
            for tok in toks {
                *tf_map.entry(tok.as_str()).or_insert(0) += 1;
            }
            let mut score = 0.0;
            for qt in &query_tokens {
                let tf = *tf_map.get(qt.as_str()).unwrap_or(&0) as f64;
                if tf <= 0.0 {
                    continue;
                }
                let doc_freq = *df.get(qt.as_str()).unwrap_or(&0) as f64;
                let idf = ((n_docs - doc_freq + 0.5) / (doc_freq + 0.5) + 1.0).ln();
                let denom = tf + k1 * (1.0 - b + b * (dl / avg_dl));
                score += idf * ((tf * (k1 + 1.0)) / denom.max(0.001));
            }
            // Slight bias toward earlier chunks when query tokens don't match (e.g. summaries)
            if score == 0.0 {
                score = 1.0 / (1.0 + chunk.index as f64);
            }
            RankedChunk {
                source: src,
                chunk,
                score,
            }
        })
        .collect();

    ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.chunk.index.cmp(&b.chunk.index))
    });

    // Ensure at least one leading chunk per checked source is considered when space permits,
    // then fill remaining slots by BM25 score.
    let mut chosen_ids: HashSet<&str> = HashSet::new();
    let mut selected: Vec<(&NotebookSource, &SourceChunk)> = Vec::new();
    let mut used_chars = 0usize;

    for src in &active_sources {
        if selected.len() >= max_passages {
            break;
        }
        if let Some(best_for_src) = ranked.iter().find(|r| r.source.id == src.id) {
            let cost = best_for_src.chunk.text.len() + 128;
            if selected.is_empty() || used_chars + cost <= budget_chars {
                chosen_ids.insert(best_for_src.chunk.chunk_id.as_str());
                selected.push((best_for_src.source, best_for_src.chunk));
                used_chars += cost;
            }
        }
    }

    for item in ranked {
        if selected.len() >= max_passages {
            break;
        }
        if chosen_ids.contains(item.chunk.chunk_id.as_str()) {
            continue;
        }
        let cost = item.chunk.text.len() + 128;
        if used_chars + cost > budget_chars {
            continue;
        }
        chosen_ids.insert(item.chunk.chunk_id.as_str());
        selected.push((item.source, item.chunk));
        used_chars += cost;
    }

    selected
        .into_iter()
        .enumerate()
        .map(|(ix, (src, chunk))| {
            let excerpt: String = chunk.text.chars().take(280).collect();
            CitationRef {
                number: ix + 1,
                source_id: src.id.clone(),
                source_title: src.title.clone(),
                chunk_id: chunk.chunk_id.clone(),
                start_line: chunk.start_line,
                end_line: chunk.end_line,
                excerpt,
            }
        })
        .collect()
}

/// Assemble the grounded prompt sent over `session/prompt` to Harness.
pub fn build_grounded_chat_prompt(notebook: &Notebook, user_question: &str) -> GroundedContext {
    let citations =
        retrieve_top_citations(notebook, user_question, 16, NOTEBOOK_CONTEXT_BUDGET_CHARS);
    let mut source_blocks = String::new();
    let mut chunk_lookup: HashMap<&str, &SourceChunk> = HashMap::new();
    for src in &notebook.sources {
        for chunk in &src.chunks {
            chunk_lookup.insert(chunk.chunk_id.as_str(), chunk);
        }
    }

    for cite in &citations {
        if let Some(chunk) = chunk_lookup.get(cite.chunk_id.as_str()) {
            source_blocks.push_str(&format!(
                "[{}] {} (lines {}-{})\n```text\n{}\n```\n\n",
                cite.number, cite.source_title, cite.start_line, cite.end_line, chunk.text
            ));
        }
    }

    let prompt = if citations.is_empty() {
        format!(
            "You are assisting inside the Hex Notebook \"{}\". No sources are currently checked.\n\
            If the question asks about the repository workspace, inspect carefully or ask the user to enable relevant Notebook sources.\n\n\
            Question:\n{}",
            notebook.title, user_question
        )
    } else {
        format!(
            "You are a grounded research assistant inside the Hex Notebook \"{}\".\n\
            Answer strictly from the checked source passages below. Whenever you state a fact, architecture detail, or quote from a passage, attach its inline citation marker like [1] or [2] right after the claim. If the sources do not cover part of the question, state that clearly rather than inventing details.\n\n\
            Checked Source Passages:\n{}\n\
            User Question:\n{}",
            notebook.title, source_blocks, user_question
        )
    };

    GroundedContext { prompt, citations }
}

/// Assemble a prompt for 1-click Studio synthesis (`Briefing Doc`, `Study Guide`, `FAQ`, `Timeline`).
pub fn build_studio_generator_prompt(
    notebook: &Notebook,
    kind: StudioGeneratorKind,
) -> GroundedContext {
    let synthetic_query = format!(
        "{} {} architecture overview workflow details",
        notebook.title,
        kind.label()
    );
    let citations = retrieve_top_citations(
        notebook,
        &synthetic_query,
        20,
        NOTEBOOK_CONTEXT_BUDGET_CHARS,
    );
    let mut chunk_lookup: HashMap<&str, &SourceChunk> = HashMap::new();
    for src in &notebook.sources {
        for chunk in &src.chunks {
            chunk_lookup.insert(chunk.chunk_id.as_str(), chunk);
        }
    }

    let mut source_blocks = String::new();
    for cite in &citations {
        if let Some(chunk) = chunk_lookup.get(cite.chunk_id.as_str()) {
            source_blocks.push_str(&format!(
                "[{}] {} (lines {}-{})\n```text\n{}\n```\n\n",
                cite.number, cite.source_title, cite.start_line, cite.end_line, chunk.text
            ));
        }
    }

    let prompt = format!(
        "You are generating a Studio \"{}\" artifact for the Hex Notebook \"{}\".\n\
        Instructions: {}\n\n\
        Use clean Markdown headings and attach inline citations [1], [2], etc. matching the passages below.\n\n\
        Checked Source Passages:\n{}",
        kind.label(),
        notebook.title,
        kind.prompt_instructions(),
        if source_blocks.is_empty() {
            "(No checked sources provided — summarize any gaps and suggest adding sources.)"
        } else {
            source_blocks.as_str()
        }
    );

    GroundedContext { prompt, citations }
}

/// Convert inline `[1]` or `[1, 2]` markers into clickable `[[1]](hex-cite://1)` Markdown links,
/// skipping fenced/inline code spans so array indexing like `arr[1]` inside code stays untouched.
pub fn linkify_citations(markdown: &str, valid_numbers: &HashSet<usize>) -> String {
    if valid_numbers.is_empty() || !markdown.contains('[') {
        return markdown.to_string();
    }

    let mut out = String::with_capacity(markdown.len() + 32);
    let mut in_fence = false;

    for line in markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            out.push_str(line);
            continue;
        }
        if in_fence {
            out.push_str(line);
            continue;
        }
        out.push_str(&linkify_line_outside_inline_code(line, valid_numbers));
    }

    out
}

fn linkify_line_outside_inline_code(line: &str, valid_numbers: &HashSet<usize>) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0usize;
    let mut in_inline_code = false;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_inline_code = !in_inline_code;
            out.push('`');
            i += 1;
            continue;
        }
        if in_inline_code {
            let ch = line[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if bytes[i] == b'[' {
            // Skip if already part of a Markdown link like `[[1]](...)` or `[text](...)`
            let prev_is_bracket = i > 0 && bytes[i - 1] == b'[';
            if !prev_is_bracket {
                if let Some(close_rel) = line[i + 1..].find(']') {
                    let close = i + 1 + close_rel;
                    let after_close = close + 1;
                    let followed_by_paren =
                        bytes.get(after_close).copied() == Some(b'(');
                    let followed_by_bracket =
                        bytes.get(after_close).copied() == Some(b']');
                    if !followed_by_paren && !followed_by_bracket {
                        let inner = &line[i + 1..close];
                        if let Some(nums) = parse_citation_numbers(inner, valid_numbers) {
                            for (idx, num) in nums.iter().enumerate() {
                                if idx > 0 {
                                    out.push(' ');
                                }
                                out.push_str(&format!("[[{num}]](hex-cite://{num})"));
                            }
                            i = close + 1;
                            continue;
                        }
                    }
                }
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn parse_citation_numbers(inner: &str, valid_numbers: &HashSet<usize>) -> Option<Vec<usize>> {
    let mut nums = Vec::new();
    for part in inner.split(',') {
        let trimmed = part.trim();
        if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n = trimmed.parse::<usize>().ok()?;
        if !valid_numbers.contains(&n) {
            return None;
        }
        nums.push(n);
    }
    (!nums.is_empty()).then_some(nums)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::notebooks::model::{fnv1a_hex, now_iso, SourceKind};

    fn make_source(id: &str, title: &str, text: &str, included: bool) -> NotebookSource {
        NotebookSource {
            id: id.into(),
            title: title.into(),
            kind: SourceKind::WorkspaceFile {
                path: title.into(),
                line_count: text.lines().count(),
            },
            included,
            char_count: text.len(),
            estimated_tokens: text.len().div_ceil(4),
            content_hash: fnv1a_hex(text),
            disk_mtime_secs: None,
            stale: false,
            added_at: now_iso(),
            updated_at: now_iso(),
            chunks: chunk_source_text(id, text),
        }
    }

    #[test]
    fn chunker_covers_all_lines_with_overlap() {
        let lines: Vec<String> = (1..=80).map(|n| format!("line {n}")).collect();
        let body = lines.join("\n");
        let chunks = chunk_source_text("s1", &body);
        assert!(chunks.len() >= 2);
        assert_eq!(chunks.first().unwrap().start_line, 1);
        assert_eq!(chunks.last().unwrap().end_line, 80);
    }

    #[test]
    fn bm25_ranks_matching_included_source_and_skips_excluded() {
        let mut nb = Notebook::new("Test");
        nb.sources.push(make_source(
            "s1",
            "auth.rs",
            "fn refresh_token() { /* jwt refresh */ }",
            true,
        ));
        nb.sources.push(make_source(
            "s2",
            "billing.rs",
            "fn invoice_total() { /* invoice ledger */ }",
            false,
        ));
        nb.sources.push(make_source(
            "s3",
            "layout.rs",
            "fn render_sidebar() { /* pixels */ }",
            true,
        ));

        let ctx = build_grounded_chat_prompt(&nb, "How does JWT refresh token work?");
        assert!(!ctx.citations.is_empty());
        assert_eq!(ctx.citations[0].source_id, "s1");
        assert!(ctx.citations.iter().all(|c| c.source_id != "s2"));
    }

    #[test]
    fn linkify_citations_converts_valid_markers_outside_code() {
        let valid: HashSet<usize> = [1, 2].into_iter().collect();
        let md = "Use JWT refresh [1, 2] and `arr[1]`.\n```rust\nlet x = arr[1];\n```\nAlso [99] stays plain.";
        let linked = linkify_citations(md, &valid);
        assert!(linked.contains("[[1]](hex-cite://1) [[2]](hex-cite://2)"));
        assert!(linked.contains("`arr[1]`"));
        assert!(linked.contains("let x = arr[1];"));
        assert!(linked.contains("[99] stays plain"));
    }
}
