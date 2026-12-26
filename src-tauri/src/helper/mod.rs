//! Private helper process protocol and supervision.

mod owner;
pub mod protocol;
pub mod service;
pub mod supervisor;

#[cfg(test)]
mod lifecycle_contract;
