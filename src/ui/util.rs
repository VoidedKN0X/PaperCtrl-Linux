// SPDX-License-Identifier: GPL-3.0-only
//! Small helpers shared by the screens.

/// An error whose text is already meant for people (shown as is).
#[derive(Debug)]
pub struct Message(pub String);
impl std::fmt::Display for Message {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Message {}

/// `Err(Message(text))`.
pub fn fail<T>(text: impl Into<String>) -> anyhow::Result<T> {
    Err(Message(text.into()).into())
}
