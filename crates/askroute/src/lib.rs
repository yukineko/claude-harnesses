//! askroute (F8): block a Stop whose final answer leaves a question / decision
//! request for the human in prose instead of calling `AskUserQuestion`.

pub mod detect;
#[cfg(test)]
mod detect_tests;
pub mod hook;
pub mod state;
pub mod transcript;
pub mod vocab;
