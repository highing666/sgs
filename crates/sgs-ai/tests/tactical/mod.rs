pub mod harness;
pub mod loyalist;
pub mod masochism_chain_retrial;
pub mod nullification;
pub mod predicates;
pub mod rebel;
pub mod renegade;
pub mod signature_combos;

use harness::TacticalPuzzle;

pub fn all_puzzles() -> Vec<TacticalPuzzle> {
    let mut puzzles = Vec::new();
    puzzles.extend(loyalist::puzzles());
    puzzles.extend(rebel::puzzles());
    puzzles.extend(renegade::puzzles());
    puzzles.extend(nullification::puzzles());
    puzzles.extend(masochism_chain_retrial::puzzles());
    puzzles.extend(signature_combos::puzzles());
    puzzles
}
