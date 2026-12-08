//! Model selector pill button and send button controls for HEX Desktop.
//!
//! Mirrors Hermes Desktop composer model pill (`app/chat/composer/model-pill.tsx`):
//! - Compact pill button embedded in composer bottom bar (mockup `.pill`)
//! - Model name label and chevron-down SVG
//! - Click toggle for model selection modal
//! - Dedicated Send/Stop action button
//!
//! (`provider_dot_color` stays available for the model-picker rows.)

use gpui::*;

use crate::theme::HermesTheme;
use crate::ui::{brand_icon_svg, icon_svg};

/// Provider brand dot color mapping.
pub fn provider_dot_color(provider_name: &str, theme: &HermesTheme) -> Rgba {
    match provider_name.to_lowercase().as_str() {
        "anthropic" | "claude" => theme.brand_color("anthropic"),
        "openai" | "gpt" => theme.brand_color("openai"),
        "google" | "gemini" => theme.brand_color("google"),
        "qwen" => theme.brand_color("qwen"),
        "local" | "ollama" | "lmstudio" => theme.sage_fg(),
        _ => theme.accent_blue(),
    }
}

/// Canonical model maker/brand identity used for tinting and vector logos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelBrand {
    Nvidia,
    OpenAi,
    Google,
    Anthropic,
    Glm,
    Qwen,
    DeepSeek,
    Meta,
    Mistral,
    XAi,
    MiniMax,
    Kimi,
    StepFun,
    Mimo,
    /// Qoder's own routing models (`Auto`, `Efficient`).
    Qoder,
    Local,
    Unknown,
}

impl ModelBrand {
    /// Brand asset stem under `assets/brands/` when a dedicated logo exists.
    pub fn brand_asset(self) -> Option<&'static str> {
        match self {
            Self::Nvidia => Some("nvidia"),
            Self::OpenAi => Some("openai"),
            Self::Google => Some("gemini"),
            Self::Anthropic => Some("anthropic"),
            Self::Glm => Some("glm"),
            Self::Qwen => Some("qwen"),
            Self::DeepSeek => Some("deepseek"),
            Self::Meta => Some("meta"),
            Self::Mistral => Some("mistral"),
            Self::XAi => Some("xai"),
            Self::MiniMax => Some("minimax"),
            Self::Kimi => Some("kimi"),
            Self::StepFun => Some("stepfun"),
            Self::Mimo => Some("mimo"),
            Self::Qoder => Some("qoder"),
            Self::Local | Self::Unknown => None,
        }
    }

    /// Signature tint color for the brand mark.
    pub fn color(self, provider_name: &str, theme: &HermesTheme) -> Rgba {
        match self {
            Self::Nvidia => theme.brand_color("nvidia"),
            Self::OpenAi => theme.brand_color("openai"),
            Self::Google => theme.brand_color("google"),
            Self::Anthropic => theme.brand_color("anthropic"),
            Self::Glm => theme.brand_color("glm"),
            Self::Qwen => theme.brand_color("qwen"),
            Self::DeepSeek => theme.brand_color("deepseek"),
            Self::Meta => theme.brand_color("meta"),
            Self::Mistral => theme.brand_color("mistral"),
            Self::XAi => theme.brand_color("xai"),
            Self::MiniMax => theme.brand_color("minimax"),
            Self::Kimi => theme.brand_color("kimi"),
            Self::StepFun => theme.brand_color("stepfun"),
            Self::Mimo => theme.brand_color("mimo"),
            // Matches the Qoder mark on the agent rail.
            Self::Qoder => theme.mockup_text_bright,
            Self::Local => theme.sage_fg(),
            Self::Unknown => provider_dot_color(provider_name, theme),
        }
    }
}

/// Resolves a model's maker/brand from its model ID and provider name.
///
/// Inspects specific model family prefixes/tokens before generic gateway
/// provider labels (e.g. `custom` / OpenAI-compatible proxies) so NVIDIA,
/// GLM, Gemini, Qwen, or DeepSeek models behind a shared endpoint retain
/// their own brand logo.
pub fn resolve_model_brand(provider_name: &str, model_id: &str) -> ModelBrand {
    let lower_id = model_id.to_lowercase();
    let lower_prov = provider_name.to_lowercase();
    let tokens: Vec<&str> = lower_id
        .split(['/', '-', '_', ':', ' ', '(', ')'])
        .filter(|tok| !tok.is_empty())
        .collect();
    let has_token = |needle: &str| tokens.contains(&needle);

    if lower_prov.contains("local")
        || lower_prov.contains("ollama")
        || lower_prov.contains("lm studio")
        || lower_prov.contains("lmstudio")
        || lower_id.contains("(ollama)")
    {
        return ModelBrand::Local;
    }

    // Maker/model family checks (most specific first; e.g. nvidia/llama -> NVIDIA).
    if lower_id.contains("nvidia") || lower_id.contains("nemotron") {
        return ModelBrand::Nvidia;
    }
    if lower_id.contains("gemini") || lower_id.contains("gemma") || has_token("google") {
        return ModelBrand::Google;
    }
    if lower_id.contains("claude")
        || has_token("haiku")
        || has_token("sonnet")
        || has_token("opus")
        || lower_id.contains("anthropic")
    {
        return ModelBrand::Anthropic;
    }
    if has_token("glm")
        || lower_id.contains("glm-")
        || lower_id.contains("zhipu")
        || lower_id.starts_with("zai-org/")
    {
        return ModelBrand::Glm;
    }
    if lower_id.contains("qwen") || has_token("qwq") {
        return ModelBrand::Qwen;
    }
    if lower_id.contains("deepseek") {
        return ModelBrand::DeepSeek;
    }
    if has_token("gpt")
        || has_token("o1")
        || has_token("o3")
        || has_token("o4")
        || lower_id.contains("chatgpt")
        || lower_id.contains("codex")
        || has_token("openai")
    {
        return ModelBrand::OpenAi;
    }
    if lower_id.contains("mistral")
        || lower_id.contains("mixtral")
        || lower_id.contains("codestral")
        || lower_id.contains("devstral")
        || lower_id.contains("pixtral")
    {
        return ModelBrand::Mistral;
    }
    if lower_id.contains("grok") || has_token("xai") || lower_id.starts_with("x-ai/") {
        return ModelBrand::XAi;
    }
    if lower_id.contains("minimax") {
        return ModelBrand::MiniMax;
    }
    if lower_id.contains("kimi") || lower_id.contains("moonshot") {
        return ModelBrand::Kimi;
    }
    if lower_id.contains("stepfun") || has_token("step") {
        return ModelBrand::StepFun;
    }
    if has_token("mimo") || lower_id.contains("xiaomi") {
        return ModelBrand::Mimo;
    }
    if lower_id.contains("llama")
        || lower_id.starts_with("meta/")
        || lower_id.starts_with("meta-llama/")
    {
        return ModelBrand::Meta;
    }

    // Provider fallback when model id lacks a family token.
    if lower_prov.contains("nvidia") {
        ModelBrand::Nvidia
    } else if lower_prov.contains("google") || lower_prov.contains("gemini") {
        ModelBrand::Google
    } else if lower_prov.contains("anthropic") || lower_prov.contains("claude") {
        ModelBrand::Anthropic
    } else if lower_prov.contains("zhipu") || lower_prov.contains("glm") {
        ModelBrand::Glm
    } else if lower_prov.contains("qwen") {
        ModelBrand::Qwen
    } else if lower_prov.contains("deepseek") {
        ModelBrand::DeepSeek
    } else if lower_prov.contains("mistral") {
        ModelBrand::Mistral
    } else if lower_prov.contains("xai") {
        ModelBrand::XAi
    } else if lower_prov.contains("meta") {
        ModelBrand::Meta
    } else if lower_prov.contains("openai") && !lower_prov.contains("custom") {
        ModelBrand::OpenAi
    } else if lower_prov.contains("qoder") {
        ModelBrand::Qoder
    } else {
        ModelBrand::Unknown
    }
}

/// Brand tint color resolved from either provider name or model ID/family.
pub fn model_brand_color(provider_name: &str, model_id: &str, theme: &HermesTheme) -> Rgba {
    resolve_model_brand(provider_name, model_id).color(provider_name, theme)
}

/// Renders a crisp tinted brand logo for a model trigger or picker row.
pub fn render_model_brand_icon(
    provider_name: &str,
    model_id: &str,
    theme: &HermesTheme,
    size: f32,
) -> AnyElement {
    let brand = resolve_model_brand(provider_name, model_id);
    let color = brand.color(provider_name, theme);
    match brand.brand_asset() {
        Some(asset) => brand_icon_svg(asset, size)
            .text_color(color)
            .into_any_element(),
        None if brand == ModelBrand::Local => icon_svg("terminal", size)
            .text_color(color)
            .into_any_element(),
        None => icon_svg("sparkles", size)
            .text_color(color)
            .into_any_element(),
    }
}

/// Renders the real vector brand logo for a coding agent harness (`HEX`, `Claude`,
/// `Codex`, `Gemini`, etc.) using the bundled SVG brand/icon assets.
pub fn render_agent_brand_icon(
    agent_id: &str,
    agent_name: &str,
    theme: &HermesTheme,
    size: f32,
    muted: bool,
) -> Svg {
    let lower_id = agent_id.to_lowercase();
    let lower_name = agent_name.to_lowercase();
    let tint = |c: Rgba| {
        if muted {
            theme.mockup_text_dim
        } else {
            c
        }
    };

    if lower_id == "hex" || lower_name == "hex" || lower_name.contains("hex agent") {
        return icon_svg("hex", size).text_color(tint(theme.mockup_text_bright));
    }
    if lower_id.contains("claude") || lower_name.contains("claude") {
        return brand_icon_svg("anthropic", size).text_color(tint(theme.brand_color("claude")));
    }
    if lower_id.contains("codex") || lower_name.contains("codex") || lower_name.contains("openai") {
        return brand_icon_svg("openai", size).text_color(tint(theme.mockup_text_bright));
    }
    if lower_id.contains("gemini") || lower_name.contains("gemini") {
        return brand_icon_svg("gemini", size).text_color(tint(theme.brand_color("gemini")));
    }
    if lower_id.contains("qwen") || lower_name.contains("qwen") {
        return brand_icon_svg("qwen", size)
            .text_color(tint(ModelBrand::Qwen.color("qwen", theme)));
    }
    if lower_id.contains("deepseek") || lower_name.contains("deepseek") {
        return brand_icon_svg("deepseek", size)
            .text_color(tint(ModelBrand::DeepSeek.color("deepseek", theme)));
    }
    if lower_id.contains("mistral") || lower_id.contains("vibe") || lower_name.contains("mistral") {
        return brand_icon_svg("mistral", size)
            .text_color(tint(ModelBrand::Mistral.color("mistral", theme)));
    }
    if lower_id.contains("glm") || lower_name.contains("glm") {
        return brand_icon_svg("glm", size).text_color(tint(ModelBrand::Glm.color("glm", theme)));
    }
    if lower_id.contains("qoder") || lower_name.contains("qoder") {
        return brand_icon_svg("qoder", size).text_color(tint(theme.mockup_text_bright));
    }
    if lower_id.contains("opencode") || lower_name.contains("opencode") {
        return brand_icon_svg("opencode", size).text_color(tint(theme.mockup_text_bright));
    }
    if lower_id.contains("kiro") || lower_name.contains("kiro") {
        return brand_icon_svg("kiro", size).text_color(tint(theme.brand_color("kiro")));
    }
    icon_svg("bolt", size).text_color(tint(theme.mockup_text))
}

/// Structured human-readable model display parts (`name` + extracted badge tags).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelDisplayParts {
    pub name: String,
    pub tags: Vec<String>,
}

impl ModelDisplayParts {
    /// Formatted string combining `name` with non-badge variant tags (e.g. `Flash`, `Fast`).
    pub fn plain_label(&self) -> String {
        let extra: Vec<&str> = self
            .tags
            .iter()
            .map(String::as_str)
            .filter(|tag| !matches!(*tag, "Free" | "Latest"))
            .collect();
        if extra.is_empty() {
            self.name.clone()
        } else {
            format!("{} {}", self.name, extra.join(" "))
        }
    }
}

/// Strips redundant trailing transport/provider tags like
/// `" (Custom OpenAI-Compatible Endpoint)"` from model display labels.
pub fn strip_provider_suffix(raw: &str) -> String {
    let mut text = raw.trim().to_string();
    const SUFFIXES: &[&str] = &[
        " (custom openai-compatible endpoint)",
        " (custom openai-compatible)",
        " (custom openai)",
        " (custom)",
        " (huggingface hub)",
        " (lm studio)",
        " (ollama)",
        " (antigravity)",
        " (anthropic)",
        " (openai)",
        " (google)",
    ];
    loop {
        let lower = text.to_lowercase();
        let mut trimmed = false;
        for suffix in SUFFIXES {
            if lower.ends_with(suffix) && text.len() > suffix.len() {
                let keep_len = text.len() - suffix.len();
                text.truncate(keep_len);
                text = text.trim_end().to_string();
                trimmed = true;
                break;
            }
        }
        if !trimmed {
            break;
        }
    }
    text
}

fn title_case_words(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut at_word_start = true;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            if at_word_start {
                out.push(ch.to_ascii_uppercase());
                at_word_start = false;
            } else {
                out.push(ch);
            }
        } else {
            out.push(ch);
            // Keep dotted version tokens (`3.0`, `5.6`) as one word boundary.
            at_word_start = ch != '.';
        }
    }
    out.trim().to_string()
}

fn apply_vendor_and_param_casing(input: &str) -> String {
    const VENDORS: &[(&str, &str)] = &[
        ("Gpt", "GPT"),
        ("Deepseek", "DeepSeek"),
        ("Glm", "GLM"),
        ("Minimax", "MiniMax"),
        ("Openai", "OpenAI"),
        ("Ernie", "ERNIE"),
        ("Mimo", "MiMo"),
        ("Bge", "BGE"),
        ("Vl", "VL"),
        ("It", "IT"),
        ("Fp8", "FP8"),
        ("Ai", "AI"),
    ];

    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_alphanumeric() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '.') {
                i += 1;
            }
            let token: String = chars[start..i].iter().collect();
            let trimmed_tok = token.trim_end_matches('.');
            let trailing_dots = &token[trimmed_tok.len()..];
            if let Some(vendor) = VENDORS
                .iter()
                .find_map(|(k, v)| trimmed_tok.eq_ignore_ascii_case(k).then_some(*v))
            {
                out.push_str(vendor);
                out.push_str(trailing_dots);
            } else if let Some(formatted_param) = format_param_count(trimmed_tok) {
                out.push_str(&formatted_param);
                out.push_str(trailing_dots);
            } else {
                out.push_str(&token);
            }
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

fn format_param_count(token: &str) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    let rest = lower.strip_suffix('b')?;
    let (prefix, digits) = if let Some(after_a) = rest.strip_prefix('a') {
        ("A", after_a)
    } else {
        ("", rest)
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    if !digits.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(format!("{prefix}{digits}B"))
}

fn strip_quant_suffix(base: &str) -> Option<(&str, String)> {
    let lower = base.to_ascii_lowercase();
    let quant_prefixes = ["-ud-q", "-ud-iq", "-q", "-iq", "-f16", "-bf16"];
    for prefix in quant_prefixes {
        if let Some(pos) = lower.rfind(prefix) {
            let suffix = &base[pos + 1..];
            let without_ud = suffix
                .strip_prefix("UD-")
                .or_else(|| suffix.strip_prefix("ud-"))
                .unwrap_or(suffix);
            let head = without_ud.split('_').next().unwrap_or(without_ud);
            let valid = (head.starts_with(['Q', 'q'])
                && head[1..].bytes().all(|b| b.is_ascii_digit()))
                || (head.len() >= 3
                    && head[..2].eq_ignore_ascii_case("iq")
                    && head[2..].bytes().all(|b| b.is_ascii_digit()))
                || head.eq_ignore_ascii_case("f16")
                || head.eq_ignore_ascii_case("bf16");
            if valid && pos > 0 {
                let mut stem = &base[..pos];
                for noise in ["-instruct", "-chat"] {
                    let stem_lower = stem.to_ascii_lowercase();
                    if let Some(np) = stem_lower.rfind(noise) {
                        let tail = &stem[np + noise.len()..];
                        if tail.is_empty()
                            || (tail.starts_with('-')
                                && tail[1..].len() == 4
                                && tail[1..].bytes().all(|b| b.is_ascii_digit()))
                        {
                            stem = &stem[..np];
                            break;
                        }
                    }
                }
                return Some((stem, head.to_ascii_uppercase()));
            }
        }
    }
    None
}

fn strip_trailing_date_pin(base: &str) -> &str {
    if let Some((head, tail)) = base.rsplit_once('-') {
        if tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_digit()) {
            return head;
        }
    }
    base
}

fn format_dotted_digit_hyphens(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    for (idx, &ch) in chars.iter().enumerate() {
        if ch == '-'
            && idx > 0
            && idx + 1 < chars.len()
            && chars[idx - 1].is_ascii_digit()
            && chars[idx + 1].is_ascii_digit()
        {
            out.push('.');
        } else {
            out.push(ch);
        }
    }
    out
}

/// Decomposes a raw model id or display label into a Hermes-style human name
/// and subtle badge tags (`Free`, `Latest`, `Fast`, `Flash`, `Thinking`, `Preview`, quant, `1M`).
pub fn model_display_parts(raw: &str) -> ModelDisplayParts {
    let stripped = strip_provider_suffix(raw);
    if stripped.is_empty() {
        return ModelDisplayParts {
            name: String::new(),
            tags: Vec::new(),
        };
    }

    // Preserve already human-formatted labels with spaces (e.g. "Local Shared").
    if stripped.contains(' ') && !stripped.to_ascii_lowercase().ends_with(":free") {
        return ModelDisplayParts {
            name: stripped,
            tags: Vec::new(),
        };
    }

    let mut base = match stripped.rfind('/') {
        Some(idx) if !stripped.contains(' ') => stripped[idx + 1..].to_string(),
        _ => stripped.clone(),
    };

    let mut is_free = false;
    if base.to_ascii_lowercase().ends_with(":free") && base.len() > 5 {
        is_free = true;
        base.truncate(base.len() - 5);
    }

    let mut context_tag: Option<String> = None;
    if let Some(open) = base.rfind('[') {
        if base.ends_with(']') && open > 0 {
            let inner = &base[open + 1..base.len() - 1];
            if !inner.is_empty()
                && inner.ends_with(['m', 'M', 'k', 'K'])
                && inner[..inner.len() - 1].bytes().all(|b| b.is_ascii_digit())
            {
                context_tag = Some(inner.to_ascii_uppercase());
                base.truncate(open);
            }
        }
    }

    const VARIANT_TAGS: &[(&str, &str)] = &[
        ("-fast", "Fast"),
        ("-flash", "Flash"),
        ("-thinking", "Thinking"),
        ("-preview", "Preview"),
        ("-latest", "Latest"),
    ];
    let mut variant_tag: Option<String> = None;
    let mut quant_tag: Option<String> = None;

    loop {
        let mut progress = false;
        if variant_tag.is_none() {
            let lower = base.to_ascii_lowercase();
            for (suffix, label) in VARIANT_TAGS {
                if lower.ends_with(suffix) && base.len() > suffix.len() {
                    variant_tag = Some((*label).to_string());
                    base.truncate(base.len() - suffix.len());
                    progress = true;
                    break;
                }
            }
        }
        if quant_tag.is_none() {
            if let Some((stem, q)) = strip_quant_suffix(&base) {
                quant_tag = Some(q);
                base = stem.to_string();
                progress = true;
            }
        }
        if !progress {
            break;
        }
    }

    base = strip_trailing_date_pin(&base).to_string();

    let lower_base = base.to_ascii_lowercase();
    let pretty_base = if lower_base.starts_with("claude-") && base.len() > 7 {
        let without_vendor = format_dotted_digit_hyphens(&base[7..]);
        apply_vendor_and_param_casing(&title_case_words(&without_vendor.replace(['-', '_'], " ")))
    } else {
        apply_vendor_and_param_casing(&title_case_words(&base.replace(['-', '_'], " ")))
    };

    let mut tags = Vec::new();
    if let Some(v) = variant_tag {
        tags.push(v);
    }
    if let Some(q) = quant_tag {
        tags.push(q);
    }
    if let Some(c) = context_tag {
        tags.push(c);
    }
    if is_free {
        tags.push("Free".to_string());
    }

    let name = if pretty_base.is_empty() {
        stripped
    } else {
        pretty_base
    };
    ModelDisplayParts { name, tags }
}

/// Formats raw model ids/labels into clean human-readable display names.
pub fn clean_model_display_label(raw: &str) -> String {
    model_display_parts(raw).plain_label()
}

/// Formats stored reasoning effort values cleanly for the inline trigger & submenu.
pub fn format_reasoning_effort_label(effort: &str) -> Option<&'static str> {
    match effort.trim().to_ascii_lowercase().as_str() {
        "none" => Some("None"),
        "minimal" => Some("Minimal"),
        "low" => Some("Low"),
        "medium" => Some("Medium"),
        "high" => Some("High"),
        "xhigh" => Some("XHigh"),
        "max" => Some("Max"),
        _ => None,
    }
}

/// Model selector trigger embedded in the composer toolbar.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelSelectorPill {
    pub provider_name: String,
    pub model_name: String,
    pub reasoning_effort: String,
    pub is_picker_open: bool,
    pub is_loading: bool,
}

impl Default for ModelSelectorPill {
    fn default() -> Self {
        // Neutral until the runtime reports the real model; never fabricate
        // a model identity before session adoption.
        Self {
            provider_name: String::new(),
            model_name: String::new(),
            reasoning_effort: String::new(),
            is_picker_open: false,
            is_loading: true,
        }
    }
}

impl ModelSelectorPill {
    pub fn new(provider_name: impl Into<String>, model_name: impl Into<String>) -> Self {
        Self {
            provider_name: provider_name.into(),
            model_name: model_name.into(),
            reasoning_effort: String::new(),
            is_picker_open: false,
            is_loading: false,
        }
    }

    pub fn set_model(&mut self, provider_name: impl Into<String>, model_name: impl Into<String>) {
        self.provider_name = provider_name.into();
        self.model_name = model_name.into();
        self.is_loading = false;
    }

    pub fn set_reasoning_effort(&mut self, effort: impl Into<String>) {
        self.reasoning_effort = effort.into();
    }

    pub fn set_loading(&mut self) {
        self.provider_name.clear();
        self.model_name.clear();
        self.is_loading = true;
    }

    pub fn toggle_picker(&mut self) {
        self.is_picker_open = !self.is_picker_open;
    }

    pub fn dot_color(&self, theme: &HermesTheme) -> Rgba {
        provider_dot_color(&self.provider_name, theme)
    }

    pub fn display_label(&self) -> &str {
        if self.model_name.is_empty() {
            "…"
        } else {
            &self.model_name
        }
    }

    pub fn clean_display_label(&self) -> String {
        if self.model_name.is_empty() {
            "…".to_string()
        } else {
            clean_model_display_label(&self.model_name)
        }
    }

    pub fn display_parts(&self) -> ModelDisplayParts {
        if self.model_name.is_empty() {
            ModelDisplayParts {
                name: "…".to_string(),
                tags: Vec::new(),
            }
        } else {
            model_display_parts(&self.model_name)
        }
    }

    pub fn formatted_effort(&self) -> Option<&'static str> {
        format_reasoning_effort_label(&self.reasoning_effort)
    }

    /// Renders the flat Qoder/Hermes-style inline model trigger:
    /// `[brand icon]  Model Name  [Free] [Reasoning Effort]  v`
    pub fn render(&self, theme: &HermesTheme) -> Div {
        let parts = self.display_parts();
        let label = parts.plain_label();
        let label_color = if self.model_name == "Not signed in" {
            theme.warning_amber
        } else if matches!(
            self.model_name.as_str(),
            "Not installed" | "Checking setup…"
        ) {
            theme.mockup_text_muted
        } else {
            theme.mockup_text
        };
        let show_free = parts.tags.iter().any(|t| t == "Free");
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(7.0))
            .rounded(px(crate::theme::RadiusTokens::CHIP))
            .px(theme.space(8.0))
            .py(theme.space(5.0))
            .text_size(theme.font(13.5))
            .line_height(px(18.0))
            .text_color(label_color)
            .hover(|s| s.bg(theme.mockup_hover))
            .child(render_model_brand_icon(
                &self.provider_name,
                &self.model_name,
                theme,
                14.0,
            ))
            .child(label);
        if show_free {
            row = row.child(
                div()
                    .px_1p5()
                    .py(theme.space(1.0))
                    .rounded(px(crate::theme::RadiusTokens::XS))
                    .bg(theme.sage_bg())
                    .border_1()
                    .border_color(theme.mockup_border)
                    .text_size(theme.font(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.sage_fg())
                    .child("FREE"),
            );
        }
        if let Some(effort) = self.formatted_effort() {
            row = row.child(
                div()
                    .text_size(theme.font(12.5))
                    .text_color(theme.mockup_text_dim)
                    .child(effort),
            );
        }
        row.child(crate::ui::pill::mockup_pill_chevron())
    }
}

/// Send / Stop action button for the composer toolbar.
#[derive(Debug, Clone, PartialEq)]
pub struct SendButton {
    pub is_streaming: bool,
    pub can_send: bool,
}

impl SendButton {
    pub fn new(is_streaming: bool, can_send: bool) -> Self {
        Self {
            is_streaming,
            can_send,
        }
    }

    pub fn icon(&self) -> &'static str {
        if self.is_streaming {
            "⏹"
        } else {
            "↑"
        }
    }

    /// Renders the circular send/stop button (mockup: 36px circle, #2a2a2a bg).
    pub fn render(&self, theme: &HermesTheme) -> Div {
        let bg_color: Hsla = if self.is_streaming {
            theme.rose_fg().into()
        } else {
            theme.mockup_track.into()
        };
        self.render_with_background(bg_color)
    }

    pub fn render_with_background(&self, bg_color: Hsla) -> Div {
        let enabled = self.is_streaming || self.can_send;
        let mut button =
            div()
                .w(px(36.0))
                .h(px(36.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(bg_color)
                .child(
                    // Mockup: 16px stroke arrow-up (#cfcfcf), stop glyph while streaming.
                    if self.is_streaming {
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(crate::theme::PILL_TEXT_COLOR)
                            .child("■")
                    } else {
                        div().flex().items_center().justify_center().child(
                            icon_svg("arrow-up", 16.0).text_color(crate::theme::PILL_TEXT_COLOR),
                        )
                    },
                );
        if enabled {
            button = button.cursor_pointer();
        } else {
            button = button.opacity(0.45).cursor_default();
        }
        button
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn test_model_pill_dot_colors() {
        let theme = HermesTheme::default();

        let anthropic_dot = provider_dot_color("Anthropic", &theme);
        assert_eq!((anthropic_dot.r * 255.0).round() as u8, 0xd9);

        let openai_dot = provider_dot_color("OpenAI", &theme);
        assert_eq!((openai_dot.r * 255.0).round() as u8, 0x10);

        let google_dot = provider_dot_color("Google", &theme);
        assert_eq!((google_dot.r * 255.0).round() as u8, 0x3b);
    }

    #[test]
    fn test_send_button_icons_and_states() {
        let disabled_send = SendButton::new(false, false);
        assert_eq!(disabled_send.icon(), "↑");

        let active_send = SendButton::new(false, true);
        assert_eq!(active_send.icon(), "↑");

        let stop_btn = SendButton::new(true, false);
        assert_eq!(stop_btn.icon(), "⏹");
    }

    #[test]
    fn test_hermes_model_display_formatting_and_free_tag() {
        assert_eq!(
            model_display_parts("gpt-6-luna"),
            ModelDisplayParts {
                name: "GPT 6 Luna".into(),
                tags: vec![],
            }
        );
        assert_eq!(
            model_display_parts("gpt-6-luna-decisions:free (Custom OpenAI-Compatible Endpoint)"),
            ModelDisplayParts {
                name: "GPT 6 Luna Decisions".into(),
                tags: vec!["Free".into()],
            }
        );
        assert_eq!(
            model_display_parts("gemini-4-neon:free"),
            ModelDisplayParts {
                name: "Gemini 4 Neon".into(),
                tags: vec!["Free".into()],
            }
        );
        assert_eq!(
            model_display_parts("anthropic/claude-haiku-4-5-20251001"),
            ModelDisplayParts {
                name: "Haiku 4.5".into(),
                tags: vec![],
            }
        );
        assert_eq!(
            model_display_parts("claude-sonnet-5[1m]"),
            ModelDisplayParts {
                name: "Sonnet 5".into(),
                tags: vec!["1M".into()],
            }
        );
        assert_eq!(
            model_display_parts("aion-rp-llama-3.1-8b"),
            ModelDisplayParts {
                name: "Aion Rp Llama 3.1 8B".into(),
                tags: vec![],
            }
        );
        assert_eq!(
            model_display_parts("zai-org/glm-5.2"),
            ModelDisplayParts {
                name: "GLM 5.2".into(),
                tags: vec![],
            }
        );
        assert_eq!(
            model_display_parts("Qwen3.6-27B-UD-Q4_K_XL"),
            ModelDisplayParts {
                name: "Qwen3.6 27B".into(),
                tags: vec!["Q4".into()],
            }
        );
        assert_eq!(clean_model_display_label("Local Shared"), "Local Shared");
        assert_eq!(clean_model_display_label("gpt-5.6-terra"), "GPT 5.6 Terra");
    }

    #[test]
    fn test_resolve_model_brand_matches_makers_over_custom_gateway() {
        assert_eq!(
            resolve_model_brand("custom", "nvidia/llama-3.1-nemotron-70b"),
            ModelBrand::Nvidia
        );
        assert_eq!(
            resolve_model_brand("custom", "gpt-6-luna"),
            ModelBrand::OpenAi
        );
        assert_eq!(resolve_model_brand("openai", "o3-mini"), ModelBrand::OpenAi);
        assert_eq!(
            resolve_model_brand("Custom OpenAI-Compatible Endpoint", "gemini-4-neon:free"),
            ModelBrand::Google
        );
        assert_eq!(
            resolve_model_brand("custom", "zai-org/glm-5.2"),
            ModelBrand::Glm
        );
        assert_eq!(
            resolve_model_brand("custom", "anthropic/claude-haiku-4-5-20251001"),
            ModelBrand::Anthropic
        );
        assert_eq!(
            resolve_model_brand("custom", "Qwen3.6-27B-UD-Q4_K_XL"),
            ModelBrand::Qwen
        );
        assert_eq!(
            resolve_model_brand("custom", "deepseek-r1"),
            ModelBrand::DeepSeek
        );
        assert_eq!(
            resolve_model_brand("custom", "meta-llama/llama-3.3-70b"),
            ModelBrand::Meta
        );
        assert_eq!(
            resolve_model_brand("custom", "mistral-large"),
            ModelBrand::Mistral
        );
        assert_eq!(
            resolve_model_brand("custom", "x-ai/grok-4"),
            ModelBrand::XAi
        );
        assert_eq!(
            resolve_model_brand("ollama", "qwen2.5-coder"),
            ModelBrand::Local
        );
        // Qoder's ids are opaque, so its rows resolve by display name.
        for (label, brand) in [
            ("mmodel_latest MiniMax-M4", ModelBrand::MiniMax),
            ("kmodel_latest Kimi-K3.1-Pro", ModelBrand::Kimi),
            ("jmodel Step-5", ModelBrand::StepFun),
            ("xmodel MiMo-V2.6-Pro", ModelBrand::Mimo),
            ("gmodel_latest GLM-5.4", ModelBrand::Glm),
            ("dfmodel DeepSeek-Flash", ModelBrand::DeepSeek),
            ("qmodel_latest Qwen4-Max", ModelBrand::Qwen),
            ("auto Auto (default)", ModelBrand::Qoder),
        ] {
            assert_eq!(resolve_model_brand("Qoder", label), brand, "{label}");
        }
        assert_eq!(
            resolve_model_brand("Claude Code", "Not signed in"),
            ModelBrand::Anthropic
        );
    }
}
