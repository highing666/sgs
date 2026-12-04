use sgs_core::Action;

/// High-level AI strength preset configured in the Lobby.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum AiPreset {
    Fast,
    #[default]
    Standard,
    Master,
}

/// Placeholder decision entry point wired against `sgs-core`.
/// Replaced by Heuristic Baseline (M3) and Belief-Biased SO-ISMCTS (M4).
pub fn choose_action(_preset: AiPreset) -> Action {
    Action::Pass
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_preset_returns_valid_core_action() {
        assert_eq!(choose_action(AiPreset::default()), Action::Pass);
    }
}
