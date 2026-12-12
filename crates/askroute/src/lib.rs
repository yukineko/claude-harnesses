//! askroute (F8): block a Stop whose final answer leaves a question / decision
//! request for the human in prose instead of calling `AskUserQuestion`.

pub mod detect;
pub mod hook;
pub mod remaining;
pub mod state;
pub mod transcript;
pub mod vocab;
