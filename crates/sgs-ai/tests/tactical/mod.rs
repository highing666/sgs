pub mod harness;
pub mod loyalist;
pub mod predicates;
pub mod rebel;
pub mod renegade;

use harness::TacticalPuzzle;

pub fn all_puzzles() -> Vec<TacticalPuzzle> {
    let mut puzzles = Vec::new();
    puzzles.extend(loyalist::puzzles());
    puzzles.extend(rebel::puzzles());
    puzzles.extend(renegade::puzzles());
    puzzles
}
