//! Minimal TeX-to-Unicode conversion for inline and block math in chat.

/// Converts a TeX math fragment into readable Unicode text.
///
/// This is deliberately a small subset (Greek letters, common operators,
/// fractions, roots, scripts, and font commands); unknown commands keep their
/// backslash form so degraded input stays honest instead of silently vanishing.
pub fn to_unicode(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::new();
    convert(&chars, &mut out);
    normalize_spaces(&out)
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

fn convert(chars: &[char], out: &mut String) {
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '\\' => i = command(chars, i, out),
            '{' => {
                let (group, next) = braced_group(chars, i + 1);
                convert(group, out);
                i = next;
            }
            '}' | '$' => i += 1,
            '^' | '_' => {
                let marker = chars[i];
                let (arg, next) = argument(chars, i + 1);
                let text = to_unicode(&chars_to_string(&arg));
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
}

/// Consumes a command starting at `start` (the backslash) and returns the next index.
fn command(chars: &[char], start: usize, out: &mut String) -> usize {
    let mut i = start + 1;
    if i >= chars.len() {
        out.push('\\');
        return i;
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
        return i;
    }
    let name_start = i;
    while i < chars.len() && chars[i].is_ascii_alphabetic() {
        i += 1;
    }
    let name: String = chars[name_start..i].iter().collect();
    match name.as_str() {
        "frac" | "dfrac" | "tfrac" => {
            let (numerator, next) = argument(chars, i);
            let (denominator, next) = argument(chars, next);
            write_fraction(&numerator, &denominator, out);
            next
        }
        "sqrt" => {
            let mut index: Option<String> = None;
            if chars.get(i) == Some(&'[') {
                let start = i + 1;
                let mut depth = 0usize;
                let mut scan = start;
                while scan < chars.len() {
                    match chars[scan] {
                        '[' => depth += 1,
                        ']' if depth == 0 => break,
                        ']' => depth -= 1,
                        _ => {}
                    }
                    scan += 1;
                }
                index = Some(chars_to_string(&chars[start..scan.min(chars.len())]));
                i = (scan + 1).min(chars.len());
            }
            let (body, next) = argument(chars, i);
            let text = to_unicode(&chars_to_string(&body));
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
            next
        }
        "text" | "textrm" | "mathrm" | "operatorname" | "mathit" | "mathbf" | "textbf"
        | "textit" | "mathsf" | "mathtt" => {
            let (body, next) = argument(chars, i);
            out.push_str(&to_unicode(&chars_to_string(&body)));
            next
        }
        "mathbb" => {
            let (body, next) = argument(chars, i);
            let text = to_unicode(&chars_to_string(&body));
            match text.trim() {
                "R" => out.push('ℝ'),
                "N" => out.push('ℕ'),
                "Z" => out.push('ℤ'),
                "Q" => out.push('ℚ'),
                "C" => out.push('ℂ'),
                _ => out.push_str(&text),
            }
            next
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
                    glyph_start + 1
                } else {
                    let name: String = chars[glyph_start..end].iter().collect();
                    if let Some(mapped) = symbol(&name) {
                        out.push_str(mapped);
                    }
                    end
                }
            } else if i < chars.len() && matches!(chars[i], '(' | ')' | '[' | ']' | '|' | '.') {
                if chars[i] != '.' {
                    out.push(chars[i]);
                }
                i + 1
            } else {
                i
            }
        }
        "quad" | "," | "limits" | "nolimits" | "displaystyle" | "textstyle" => {
            out.push(' ');
            i
        }
        "qquad" => {
            out.push_str("  ");
            i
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
            i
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

fn write_fraction(numerator: &[char], denominator: &[char], out: &mut String) {
    let num = to_unicode(&numerator.iter().collect::<String>());
    let den = to_unicode(&denominator.iter().collect::<String>());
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
}

/// Reads the argument of a script/fraction: a braced group, a command, or one character.
fn argument(chars: &[char], start: usize) -> (Vec<char>, usize) {
    let mut i = start;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() {
        return (Vec::new(), i);
    }
    if chars[i] == '{' {
        let (group, next) = braced_group(chars, i + 1);
        return (group.to_vec(), next);
    }
    if chars[i] == '\\' {
        let mut text = String::new();
        let next = command(chars, i, &mut text);
        return (text.chars().collect(), next);
    }
    (vec![chars[i]], i + 1)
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
}
