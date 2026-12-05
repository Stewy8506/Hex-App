//! Conversation forking helpers.
//!
//! The runtime has no server-side fork, so a fork is a fresh session whose
//! first prompt carries a compact transcript recap of the turns the operator
//! chose to keep. This module builds that recap and keeps it inside a fixed
//! character budget, preferring the most recent turns.

/// One kept turn of the source conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForkTurn {
    pub user: bool,
    pub text: String,
}

/// Budget for the recap body, excluding the framing headers.
pub const SEED_BODY_LIMIT: usize = 6_000;

const HEADER: &str = "Context from a forked conversation (earlier turns, oldest first):";
const FOOTER: &str = "End of forked context. Continue the conversation from here.";

impl ForkTurn {
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            user: true,
            text: text.into(),
        }
    }

    pub fn assistant(text: impl Into<String>) -> Self {
        Self {
            user: false,
            text: text.into(),
        }
    }
}

/// Builds the recap prompt prefix. Returns `None` when no turn carries text.
///
/// Turns are included newest-first until `limit` is exhausted, so the tail of
/// the conversation — the part the model most needs — always survives. A turn
/// that straddles the budget is kept as its leading slice marked with `…`.
pub fn build_seed(turns: &[ForkTurn], limit: usize) -> Option<String> {
    let mut body = String::new();
    let mut truncated = false;
    for turn in turns.iter().rev() {
        let text = turn.text.trim();
        if text.is_empty() {
            continue;
        }
        let label = if turn.user { "User: " } else { "Assistant: " };
        let remaining = limit.saturating_sub(body.chars().count());
        if remaining <= label.chars().count() + 24 {
            truncated = true;
            break;
        }
        let budget = remaining - label.chars().count();
        if text.chars().count() > budget {
            // Older turns are never clipped: the recap drops them wholesale
            // so the model sees complete statements. Only the newest turn —
            // the one with no body yet — is ever sliced.
            truncated = true;
            if body.is_empty() {
                let head: String = text.chars().take(budget.saturating_sub(1)).collect();
                body.insert_str(0, &format!("{label}{head}…\n\n"));
            }
            break;
        }
        body.insert_str(0, &format!("{label}{text}\n\n"));
    }
    if body.trim().is_empty() {
        return None;
    }
    let mut seed = String::with_capacity(body.len() + HEADER.len() + FOOTER.len() + 4);
    seed.push_str(HEADER);
    seed.push('\n');
    if truncated {
        seed.push_str("(earlier turns omitted)\n");
    }
    seed.push('\n');
    seed.push_str(body.trim_end());
    seed.push_str("\n\n");
    seed.push_str(FOOTER);
    Some(seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_history_has_no_seed() {
        assert_eq!(build_seed(&[], SEED_BODY_LIMIT), None);
        assert_eq!(
            build_seed(
                &[ForkTurn::user("   "), ForkTurn::assistant("")],
                SEED_BODY_LIMIT
            ),
            None
        );
    }

    #[test]
    fn seed_labels_roles_in_order() {
        let seed = build_seed(
            &[
                ForkTurn::user("Fix the parser"),
                ForkTurn::assistant("Done."),
            ],
            SEED_BODY_LIMIT,
        )
        .unwrap();
        let user_at = seed.find("User: Fix the parser").unwrap();
        let assistant_at = seed.find("Assistant: Done.").unwrap();
        assert!(user_at < assistant_at);
        assert!(seed.starts_with(HEADER));
        assert!(seed.ends_with(FOOTER));
    }

    #[test]
    fn seed_keeps_the_newest_turns_within_budget() {
        let turns = vec![
            ForkTurn::user("old".repeat(50)),
            ForkTurn::assistant("middle answer"),
            ForkTurn::user("latest question"),
        ];
        let seed = build_seed(&turns, 80).unwrap();
        assert!(seed.contains("latest question"));
        assert!(seed.contains("middle answer"));
        assert!(seed.contains("earlier turns omitted"));
        assert!(!seed.contains("oldoldold"));
    }

    #[test]
    fn oversize_turn_is_clipped_not_dropped() {
        let seed = build_seed(&[ForkTurn::user("x".repeat(10_000))], 200).unwrap();
        assert!(seed.contains("xxx"));
        assert!(seed.contains('…'));
    }
}
