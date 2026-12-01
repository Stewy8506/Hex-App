//! Minimal TeX-to-Unicode conversion for inline and block math in chat.

const MAX_TEX_DEPTH: usize = 64;

/// Converts a TeX math fragment into readable Unicode text.
///
/// This is deliberately a small subset (Greek letters, common operators,
/// fractions, roots, scripts, and font commands); unknown commands keep their
/// backslash form so degraded input stays honest instead of silently vanishing.
pub fn to_unicode(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::new();
    match convert(&chars, 0, &mut out) {
        Ok(()) => normalize_spaces(&out),
        Err(()) => normalize_spaces(source),
    }
}

fn to_unicode_nested(chars: &[char], depth: usize) -> Result<String, ()> {
    let mut out = String::new();
    convert(chars, depth, &mut out)?;
    Ok(normalize_spaces(&out))
}

fn normalize_spaces(input: &str) -> String {
    let mut out = String::new();
    let mut last_space = false;
    for ch in input.chars() {
        if ch == ' ' || ch == '\t' {
            if !last_space && !out.is_empty() {
                out.push(' ');
            }
            last_space = true;
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    out.trim().to_string()
}

fn convert(chars: &[char], depth: usize, out: &mut String) -> Result<(), ()> {
    if depth > MAX_TEX_DEPTH {
        return Err(());
    }
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i = command(chars, i, depth, out)?,
            '{' => {
                let (group, next) = braced_group(chars, i + 1);
                convert(group, depth + 1, out)?;
                i = next;
            }
            '}' | '$' => i += 1,
            '^' | '_' => {
                let marker = chars[i];
                let (arg, next) = argument(chars, i + 1, depth + 1)?;
                let text = to_unicode_nested(&arg, depth + 1)?;
                let mapped = if marker == '^' {
                    superscript(&text)
                } else {
                    subscript(&text)
                };
                match mapped {
                    Some(mapped) => out.push_str(&mapped),
                    None => {
                        out.push(marker);
                        out.push('(');
                        out.push_str(&text);
                        out.push(')');
                    }
                }
                i = next;
            }
            '&' => {
                out.push(' ');
                i += 1;
            }
            '~' => {
                out.push('\u{00A0}');
                i += 1;
            }
            ch => {
                out.push(ch);
                i += 1;
            }
        }
    }
    Ok(())
}

/// Consumes a command starting at `start` (the backslash) and returns the next index.
fn command(chars: &[char], start: usize, depth: usize, out: &mut String) -> Result<usize, ()> {
    let mut i = start + 1;
    if i >= chars.len() {
        out.push('\\');
        return Ok(i);
    }
    if !chars[i].is_ascii_alphabetic() {
        let symbol = chars[i];
        i += 1;
        match symbol {
            ',' | ';' | ':' | ' ' => out.push(' '),
            '!' => {}
            '\\' => out.push(' '),
            _ => out.push(symbol),
        }
        return Ok(i);
    }
    let name_start = i;
    while i < chars.len() && chars[i].is_ascii_alphabetic() {
        i += 1;
    }
    let name: String = chars[name_start..i].iter().collect();
    match name.as_str() {
        "frac" | "dfrac" | "tfrac" => {
            let (numerator, next) = argument(chars, i, depth + 1)?;
            let (denominator, next) = argument(chars, next, depth + 1)?;
            write_fraction(&numerator, &denominator, depth + 1, out)?;
            Ok(next)
        }
        "sqrt" => {
            let mut index: Option<String> = None;
            if chars.get(i) == Some(&'[') {
                let start = i + 1;
                let mut bracket_depth = 0usize;
                let mut scan = start;
                while scan < chars.len() {
                    match chars[scan] {
                        '[' => bracket_depth += 1,
                        ']' if bracket_depth == 0 => break,
                        ']' => bracket_depth -= 1,
                        _ => {}
                    }
                    scan += 1;
                }
                index = Some(chars_to_string(&chars[start..scan.min(chars.len())]));
                i = (scan + 1).min(chars.len());
            }
            let (body, next) = argument(chars, i, depth + 1)?;
            let text = to_unicode_nested(&body, depth + 1)?;
            match index.as_deref().map(str::trim) {
                Some("3") => {
                    out.push('∛');
                    push_radical_body(out, &text);
                }
                Some("4") => {
                    out.push('∜');
                    push_radical_body(out, &text);
                }
                Some(n) if !n.is_empty() && n != "2" => {
                    push_radical_body(out, &text);
                    out.push_str("^(1/");
                    out.push_str(n);
                    out.push(')');
                }
                _ => {
                    out.push('√');
                    push_radical_body(out, &text);
                }
            }
            Ok(next)
        }
        "text" | "textrm" | "mathrm" | "operatorname" | "mathit" | "mathbf" | "textbf"
        | "textit" | "mathsf" | "mathtt" => {
            let (body, next) = argument(chars, i, depth + 1)?;
            out.push_str(&to_unicode_nested(&body, depth + 1)?);
            Ok(next)
        }
        "mathbb" => {
            let (body, next) = argument(chars, i, depth + 1)?;
            let text = to_unicode_nested(&body, depth + 1)?;
            match text.trim() {
                "R" => out.push('ℝ'),
                "N" => out.push('ℕ'),
                "Z" => out.push('ℤ'),
                "Q" => out.push('ℚ'),
                "C" => out.push('ℂ'),
                _ => out.push_str(&text),
            }
            Ok(next)
        }
        "left" | "right" | "big" | "Big" | "bigl" | "bigr" | "Bigl" | "Bigr" | "bigg"
        | "Bigg" => {
            if i < chars.len() && chars[i] == '\\' {
                let glyph_start = i + 1;
                let mut end = glyph_start;
                while end < chars.len() && chars[end].is_ascii_alphabetic() {
                    end += 1;
                }
                if end == glyph_start {
                    // Escaped punctuation delimiter such as \{ \} \| \< \>; \. is invisible.
                    if glyph_start < chars.len() && chars[glyph_start] != '.' {
                        out.push(chars[glyph_start]);
                    }
                    Ok(glyph_start + 1)
                } else {
                    let name: String = chars[glyph_start..end].iter().collect();
                    if let Some(mapped) = symbol(&name) {
                        out.push_str(mapped);
                    }
                    Ok(end)
                }
            } else if i < chars.len() && matches!(chars[i], '(' | ')' | '[' | ']' | '|' | '.') {
                if chars[i] != '.' {
                    out.push(chars[i]);
                }
                Ok(i + 1)
            } else {
                Ok(i)
            }
        }
        "quad" | "," | "limits" | "nolimits" | "displaystyle" | "textstyle" => {
            out.push(' ');
            Ok(i)
        }
        "qquad" => {
            out.push_str("  ");
            Ok(i)
        }
        _ => {
            match symbol(&name) {
                Some(mapped) => out.push_str(mapped),
                None => match function_name(&name) {
                    Some(mapped) => out.push_str(mapped),
                    None => {
                        out.push('\\');
                        out.push_str(&name);
                    }
                },
            }
            Ok(i)
        }
    }
}

fn chars_to_string(chars: &[char]) -> String {
    chars.iter().collect()
}

fn push_radical_body(out: &mut String, text: &str) {
    if text.chars().count() > 1 && !text.starts_with('(') {
        out.push('(');
        out.push_str(text);
        out.push(')');
    } else {
        out.push_str(text);
    }
}

fn write_fraction(
    numerator: &[char],
    denominator: &[char],
    depth: usize,
    out: &mut String,
) -> Result<(), ()> {
    let num = to_unicode_nested(numerator, depth)?;
    let den = to_unicode_nested(denominator, depth)?;
    if num.chars().count() > 1 && !num.starts_with('(') {
        out.push('(');
        out.push_str(&num);
        out.push(')');
    } else {
        out.push_str(&num);
    }
    out.push('/');
    if den.chars().count() > 1 && !den.starts_with('(') {
        out.push('(');
        out.push_str(&den);
        out.push(')');
    } else {
        out.push_str(&den);
    }
    Ok(())
}

/// Reads the argument of a script/fraction: a braced group, a command, or one character.
fn argument(chars: &[char], start: usize, depth: usize) -> Result<(Vec<char>, usize), ()> {
    if depth > MAX_TEX_DEPTH {
        return Err(());
    }
    let mut i = start;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() {
        return Ok((Vec::new(), i));
    }
    if chars[i] == '{' {
        let (group, next) = braced_group(chars, i + 1);
        return Ok((group.to_vec(), next));
    }
    if chars[i] == '\\' {
        let mut text = String::new();
        let next = command(chars, i, depth + 1, &mut text)?;
        return Ok((text.chars().collect(), next));
    }
    Ok((vec![chars[i]], i + 1))
}

/// Returns the contents of a `{...}` group whose body starts at `start`, plus the index after `}`.
fn braced_group(chars: &[char], start: usize) -> (&[char], usize) {
    let mut depth = 1usize;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return (&chars[start..i], i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    (&chars[start.min(chars.len())..], chars.len())
}

fn superscript(text: &str) -> Option<String> {
    let mut out = String::new();
    for ch in text.chars() {
        out.push(match ch {
            '0' => '⁰',
            '1' => '¹',
            '2' => '²',
            '3' => '³',
            '4' => '⁴',
            '5' => '⁵',
            '6' => '⁶',
            '7' => '⁷',
            '8' => '⁸',
            '9' => '⁹',
            '+' => '⁺',
            '-' | '−' => '⁻',
            '=' => '⁼',
            '(' => '⁽',
            ')' => '⁾',
            'a' => 'ᵃ',
            'b' => 'ᵇ',
            'c' => 'ᶜ',
            'd' => 'ᵈ',
            'e' => 'ᵉ',
            'f' => 'ᶠ',
            'g' => 'ᵍ',
            'h' => 'ʰ',
            'i' => 'ⁱ',
            'j' => 'ʲ',
            'k' => 'ᵏ',
            'l' => 'ˡ',
            'm' => 'ᵐ',
            'n' => 'ⁿ',
            'o' => 'ᵒ',
            'p' => 'ᵖ',
            'r' => 'ʳ',
            's' => 'ˢ',
            't' => 'ᵗ',
            'u' => 'ᵘ',
            'v' => 'ᵛ',
            'w' => 'ʷ',
            'x' => 'ˣ',
            'y' => 'ʸ',
            'z' => 'ᶻ',
            'A' => 'ᴬ',
            'B' => 'ᴮ',
            'D' => 'ᴰ',
            'E' => 'ᴱ',
            'G' => 'ᴳ',
            'H' => 'ᴴ',
            'I' => 'ᴵ',
            'J' => 'ᴶ',
            'K' => 'ᴷ',
            'L' => 'ᴸ',
            'M' => 'ᴹ',
            'N' => 'ᴺ',
            'O' => 'ᴼ',
            'P' => 'ᴾ',
            'R' => 'ᴿ',
            'T' => 'ᵀ',
            'U' => 'ᵁ',
            'V' => 'ⱽ',
            'W' => 'ᵂ',
            _ => return None,
        });
    }
    Some(out)
}

fn subscript(text: &str) -> Option<String> {
    let mut out = String::new();
    for ch in text.chars() {
        out.push(match ch {
            '0' => '₀',
            '1' => '₁',
            '2' => '₂',
            '3' => '₃',
            '4' => '₄',
            '5' => '₅',
            '6' => '₆',
            '7' => '₇',
            '8' => '₈',
            '9' => '₉',
            '+' => '₊',
            '-' | '−' => '₋',
            '=' => '₌',
            '(' => '₍',
            ')' => '₎',
            'a' => 'ₐ',
            'e' => 'ₑ',
            'h' => 'ₕ',
            'i' => 'ᵢ',
            'j' => 'ⱼ',
            'k' => 'ₖ',
            'l' => 'ₗ',
            'm' => 'ₘ',
            'n' => 'ₙ',
            'o' => 'ₒ',
            'p' => 'ₚ',
            'r' => 'ᵣ',
            's' => 'ₛ',
            't' => 'ₜ',
            'u' => 'ᵤ',
            'v' => 'ᵥ',
            'x' => 'ₓ',
            _ => return None,
        });
    }
    Some(out)
}

fn function_name(name: &str) -> Option<&'static str> {
    Some(match name {
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "cot" => "cot",
        "sec" => "sec",
        "csc" => "csc",
        "arcsin" => "arcsin",
        "arccos" => "arccos",
        "arctan" => "arctan",
        "sinh" => "sinh",
        "cosh" => "cosh",
        "tanh" => "tanh",
        "log" => "log",
        "ln" => "ln",
        "exp" => "exp",
        "lim" => "lim",
        "max" => "max",
        "min" => "min",
        "sup" => "sup",
        "inf" => "inf",
        "det" => "det",
        "dim" => "dim",
        "ker" => "ker",
        "deg" => "deg",
        "gcd" => "gcd",
        "mod" => "mod",
        _ => return None,
    })
}

fn symbol(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" => "ε",
        "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" => "θ",
        "vartheta" => "ϑ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "omicron" => "ο",
        "pi" => "π",
        "varpi" => "ϖ",
        "rho" => "ρ",
        "varrho" => "ϱ",
        "sigma" => "σ",
        "varsigma" => "ς",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" => "φ",
        "varphi" => "ϕ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        "times" => "×",
        "cdot" => "·",
        "div" => "÷",
        "pm" => "±",
        "mp" => "∓",
        "ast" => "∗",
        "star" => "⋆",
        "circ" => "∘",
        "bullet" => "•",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "leq" | "le" => "≤",
        "geq" | "ge" => "≥",
        "neq" | "ne" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "propto" => "∝",
        "ll" => "≪",
        "gg" => "≫",
        "infty" => "∞",
        "partial" => "∂",
        "nabla" => "∇",
        "forall" => "∀",
        "exists" => "∃",
        "nexists" => "∄",
        "emptyset" | "varnothing" => "∅",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "setminus" => "∖",
        "wedge" | "land" => "∧",
        "vee" | "lor" => "∨",
        "neg" | "lnot" => "¬",
        "to" | "rightarrow" => "→",
        "leftarrow" => "←",
        "gets" => "←",
        "uparrow" => "↑",
        "downarrow" => "↓",
        "leftrightarrow" => "↔",
        "Leftrightarrow" | "iff" => "⇔",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "mapsto" => "↦",
        "longrightarrow" => "⟶",
        "longleftarrow" => "⟵",
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "top" => "⊤",
        "bot" => "⊥",
        "angle" => "∠",
        "perp" => "⊥",
        "parallel" => "∥",
        "degree" => "°",
        "prime" => "′",
        "ell" => "ℓ",
        "hbar" => "ℏ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "ldots" | "dots" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "vert" => "|",
        "Vert" => "‖",
        "backslash" => "\\",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::to_unicode;

    #[test]
    fn converts_greek_and_operators() {
        assert_eq!(to_unicode("\\alpha + \\beta \\leq \\infty"), "α + β ≤ ∞");
        assert_eq!(to_unicode("x \\in \\mathbb{R}"), "x ∈ ℝ");
        assert_eq!(to_unicode("a \\times b \\cdot c"), "a × b · c");
    }

    #[test]
    fn converts_fractions_roots_and_scripts() {
        assert_eq!(to_unicode("\\frac{a}{b}"), "a/b");
        assert_eq!(to_unicode("\\frac{x+1}{2}"), "(x+1)/2");
        assert_eq!(to_unicode("\\sqrt{2}"), "√2");
        assert_eq!(to_unicode("\\sqrt{x+1}"), "√(x+1)");
        assert_eq!(to_unicode("\\sqrt[3]{8}"), "∛8");
        assert_eq!(to_unicode("\\sqrt[3]{x+1}"), "∛(x+1)");
        assert_eq!(to_unicode("\\sqrt[5]{x}"), "x^(1/5)");
        assert_eq!(to_unicode("x^2 + y_1"), "x² + y₁");
        assert_eq!(to_unicode("e^{i\\pi}"), "e^(iπ)");
        assert_eq!(to_unicode("a_{n+1}"), "aₙ₊₁");
    }

    #[test]
    fn renders_braced_and_named_delimiters() {
        assert_eq!(to_unicode("\\left\\{ x \\right\\}"), "{ x }");
        assert_eq!(to_unicode("\\left\\langle a \\right\\rangle"), "⟨ a ⟩");
        assert_eq!(to_unicode("\\left| x \\right|"), "| x |");
    }

    #[test]
    fn keeps_unknown_commands_and_escaped_symbols() {
        assert_eq!(to_unicode("\\foo{bar}"), "\\foobar");
        assert_eq!(to_unicode("50\\%"), "50%");
        assert_eq!(to_unicode("a \\, b"), "a b");
    }

    #[test]
    fn ignores_delimiter_sizing_commands() {
        assert_eq!(to_unicode("\\left( x \\right)"), "( x )");
        assert_eq!(to_unicode("\\lim_{x \\to 0}"), "lim_(x → 0)");
    }

    #[test]
    fn deeply_nested_braces_fall_back_to_source_without_overflow() {
        let nested = format!("{}x{}", "{".repeat(200), "}".repeat(200));
        assert_eq!(to_unicode(&nested), nested);
    }
}
